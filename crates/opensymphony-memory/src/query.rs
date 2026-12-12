pub fn brief(config: &MemoryConfig, issue_key: &str) -> Result<String, MemoryError> {
    brief_with_scope(config, issue_key, &MemoryScopeFilter::default())
}

pub fn load_issue_capsule(config: &MemoryConfig, issue_key: &str) -> Result<String, MemoryError> {
    load_issue_capsule_with_scope(config, issue_key, &MemoryScopeFilter::default())
}

pub fn load_issue_capsule_with_scope(
    config: &MemoryConfig,
    issue_key: &str,
    scope: &MemoryScopeFilter,
) -> Result<String, MemoryError> {
    let issue_key = normalize_issue_key(issue_key);
    let indexed = scoped_issues(config, Some(&issue_key), scope)?
        .into_iter()
        .next()
        .ok_or_else(|| {
            MemoryError::InvalidInput(format!(
                "no capsule found for {issue_key} in the requested scope"
            ))
        })?;
    if !indexed_issue_matches_scope(config, &indexed, scope) {
        return Err(MemoryError::InvalidInput(format!(
            "no capsule found for {issue_key} in the requested scope"
        )));
    }
    for path in indexed_capsule_paths(config, &indexed) {
        match fs::read_to_string(&path) {
            Ok(contents) => return Ok(contents),
            Err(error) if error.kind() == io::ErrorKind::NotFound => continue,
            Err(source) => return Err(MemoryError::ReadFile { path, source }),
        }
    }
    Ok(indexed.body)
}

pub fn brief_with_scope(
    config: &MemoryConfig,
    issue_key: &str,
    scope: &MemoryScopeFilter,
) -> Result<String, MemoryError> {
    let issue_key = normalize_issue_key(issue_key);
    let indexed = scoped_issues(config, Some(&issue_key), scope)?
        .into_iter()
        .next()
        .ok_or_else(|| {
            MemoryError::InvalidInput(format!(
                "no capsule found for {issue_key} in the requested scope"
            ))
        })?;
    if !indexed_issue_matches_scope(config, &indexed, scope) {
        return Err(MemoryError::InvalidInput(format!(
            "no capsule found for {issue_key} in the requested scope"
        )));
    }
    let mut brief = render_indexed_brief(config, &indexed, scope);
    if let Some(lines) =
        guidance(config, scope, &BTreeSet::from([issue_key.clone()]))?.get(&issue_key)
    {
        brief.push_str(&format!("\n## Reviewed guidance\n\n{}\n", lines.join("\n")));
    }
    Ok(brief)
}

fn render_indexed_brief(
    config: &MemoryConfig,
    indexed: &IndexedIssue,
    scope: &MemoryScopeFilter,
) -> String {
    let mut output = String::new();
    output.push_str(&format!("# {}: {}\n\n", indexed.issue_key, indexed.title));
    output.push_str(&format!(
        "- Capsule: {}\n",
        display_capsule_path(config, indexed, scope)
    ));
    output.push_str(&format!("- Visibility: {}\n", indexed.visibility));
    let areas = indexed.areas_for_scope(config, scope);
    if !areas.is_empty() {
        output.push_str(&format!("- Areas: {}\n", areas.join(", ")));
    }
    output.push('\n');
    output.push_str(&compact_capsule_body(&indexed.body));
    output
}

fn display_capsule_path(
    config: &MemoryConfig,
    indexed: &IndexedIssue,
    scope: &MemoryScopeFilter,
) -> String {
    let source_ref_repositories = indexed
        .source_refs
        .iter()
        .filter_map(|source| source.repo_id.as_deref())
        .filter(|repository_id| config.repository_sources.contains_key(*repository_id))
        .collect::<BTreeSet<_>>();
    let scope_repositories = indexed
        .scope_refs
        .iter()
        .filter(|scope| scope.kind == KnowledgeScopeKind::Repository)
        .map(|scope| scope.id.as_str())
        .filter(|repository_id| config.repository_sources.contains_key(*repository_id))
        .collect::<BTreeSet<_>>();
    let path_repositories = config
        .repository_sources
        .iter()
        .filter(|(_, source)| indexed.capsule_path.strip_prefix(&source.root).is_ok())
        .map(|(repository_id, _)| repository_id.as_str())
        .collect::<BTreeSet<_>>();
    let requested_repository_id = requested_repository_id(config, scope);
    let repository_id = if let Some(requested_repository_id) = requested_repository_id.as_deref() {
        let owns_requested_repository =
            indexed_issue_matches_repo(config, indexed, requested_repository_id);
        (owns_requested_repository
            && (path_repositories.is_empty()
                || path_repositories.contains(requested_repository_id)))
        .then_some(requested_repository_id)
    } else if path_repositories.len() == 1 {
        path_repositories.iter().next().copied()
    } else if path_repositories.is_empty() {
        let mut candidates = source_ref_repositories;
        candidates.extend(scope_repositories);
        (candidates.len() == 1).then(|| {
            candidates
                .into_iter()
                .next()
                .expect("one repository candidate")
        })
    } else {
        None
    };
    let bundle_relative_path = repository_id
        .and_then(|repository_id| config.repository_sources.get(repository_id))
        .and_then(|source| indexed.capsule_path.strip_prefix(&source.root).ok())
        .or_else(|| indexed.capsule_path.strip_prefix(&config.memory_root).ok())
        .or_else(|| indexed.capsule_path.strip_prefix(&config.repo_root).ok())
        .map(|path| path.display().to_string())
        .filter(|path| !path.is_empty())
        .or_else(|| {
            indexed
                .capsule_path
                .is_relative()
                .then(|| indexed.capsule_path.display().to_string())
        })
        .or_else(|| {
            indexed
                .capsule_path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
        })
        .unwrap_or_else(|| "memory-capsule".to_string());

    repository_id
        .map(|repository_id| format!("{repository_id}:{bundle_relative_path}"))
        .unwrap_or(bundle_relative_path)
}

fn requested_repository_id(config: &MemoryConfig, scope: &MemoryScopeFilter) -> Option<String> {
    let requested = scope.repo.as_deref().and_then(normalize_optional)?;
    if config.repository_sources.contains_key(&requested) {
        return Some(requested);
    }
    let requested_root = Path::new(&requested).canonicalize().ok()?;
    config
        .repository_sources
        .iter()
        .find(|(_, source)| source.root.canonicalize().ok().as_ref() == Some(&requested_root))
        .map(|(repository_id, _)| repository_id.clone())
}

fn indexed_capsule_paths(config: &MemoryConfig, indexed: &IndexedIssue) -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let add_path = |paths: &mut Vec<PathBuf>, path: PathBuf| {
        if !paths.contains(&path) {
            paths.push(path);
        }
    };
    let mut owning_repositories = indexed
        .source_refs
        .iter()
        .filter_map(|source| source.repo_id.as_deref())
        .filter(|repository_id| config.repository_sources.contains_key(*repository_id))
        .collect::<BTreeSet<_>>();
    owning_repositories.extend(
        indexed
            .scope_refs
            .iter()
            .filter(|scope| scope.kind == KnowledgeScopeKind::Repository)
            .map(|scope| scope.id.as_str())
            .filter(|repository_id| config.repository_sources.contains_key(*repository_id)),
    );
    let mut allowed_roots = vec![config.memory_root.clone()];
    if owning_repositories.len() == 1
        && let Some(repository_id) = owning_repositories.iter().next()
        && let Some(source) = config.repository_sources.get(*repository_id)
    {
        allowed_roots.push(source.root.clone());
    }
    if indexed.capsule_path.is_absolute() {
        if let Ok(resolved_path) = indexed.capsule_path.canonicalize()
            && allowed_roots
                .iter()
                .filter_map(|root| root.canonicalize().ok())
                .any(|root| resolved_path.starts_with(root))
        {
            add_path(&mut paths, resolved_path);
        }
    } else {
        if owning_repositories.len() == 1 {
            let repository_id = owning_repositories
                .into_iter()
                .next()
                .expect("one owning repository");
            if let Some(source) = config.repository_sources.get(repository_id) {
                let candidate = source.root.join(&indexed.capsule_path);
                if ensure_repo_contained(&source.root, &candidate).is_ok() {
                    add_path(&mut paths, candidate);
                }
            }
        }
        let candidate = config.memory_root.join(&indexed.capsule_path);
        if ensure_repo_contained(&config.memory_root, &candidate).is_ok() {
            add_path(&mut paths, candidate);
        }
    }
    paths
}

pub fn search(
    config: &MemoryConfig,
    query: &str,
    limit: usize,
) -> Result<Vec<SearchResult>, MemoryError> {
    search_with_scope(config, query, limit, &MemoryScopeFilter::default())
}

pub fn search_with_scope(
    config: &MemoryConfig,
    query: &str,
    limit: usize,
    scope: &MemoryScopeFilter,
) -> Result<Vec<SearchResult>, MemoryError> {
    search_under(config, query, limit, scope, scope)
}

fn search_under(
    config: &MemoryConfig,
    query: &str,
    limit: usize,
    scope: &MemoryScopeFilter,
    grant: &MemoryScopeFilter,
) -> Result<Vec<SearchResult>, MemoryError> {
    let terms = normalize_query_terms(query);
    if terms.is_empty() {
        return Err(MemoryError::InvalidInput(
            "search query must not be empty".to_string(),
        ));
    }

    let mut scored = Vec::new();
    let scopes = [scope, grant];
    let issues = scoped_issues_under(config, None, &scopes)?;
    let reviewed = guidance_under(
        config,
        &scopes,
        &issues.iter().map(|i| i.issue_key.clone()).collect(),
    )?;
    for mut indexed in issues {
        if let Some(lines) = reviewed.get(&indexed.issue_key) {
            indexed.body = format!("{}\n{}", lines.join("\n"), indexed.body);
        }
        let haystack = format!(
            "{} {} {} {}",
            indexed.issue_key,
            indexed.title,
            indexed.labels.join(" "),
            indexed.body
        )
        .to_ascii_lowercase();
        let matches = terms
            .iter()
            .filter(|term| haystack.contains(term.as_str()))
            .count();
        // Break bag-of-words ties with phrase evidence. Two unrelated
        // clauses mentioning both terms should not outrank the exact subject.
        let score = 2 * matches
            + usize::from(
                matches > 0
                    && terms.len() > 1
                    && haystack.contains(&query.trim().to_ascii_lowercase()),
            );
        if score > 0 {
            scored.push((
                score,
                SearchResult {
                    issue_key: indexed.issue_key.clone(),
                    title: indexed.title.clone(),
                    capsule_path: PathBuf::from(display_capsule_path(config, &indexed, scope)),
                    areas: indexed.areas_for_scope(config, scope),
                    snippet: snippet_for_terms(&indexed.body, &terms),
                },
            ));
        }
    }
    scored.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| left.1.issue_key.cmp(&right.1.issue_key))
    });
    Ok(scored
        .into_iter()
        .take(limit.max(1))
        .map(|(_, result)| result)
        .collect())
}

pub fn related_by_issue(
    config: &MemoryConfig,
    issue_key: &str,
    limit: usize,
) -> Result<Vec<SearchResult>, MemoryError> {
    related_by_issue_with_scope(config, issue_key, limit, &MemoryScopeFilter::default())
}

pub fn related_by_issue_with_scope(
    config: &MemoryConfig,
    issue_key: &str,
    limit: usize,
    scope: &MemoryScopeFilter,
) -> Result<Vec<SearchResult>, MemoryError> {
    let issue_key = normalize_issue_key(issue_key);
    let indexed = scoped_issues(config, Some(&issue_key), scope)?
        .into_iter()
        .next()
        .ok_or_else(|| {
            MemoryError::InvalidInput(format!(
                "no capsule found for {issue_key} in the requested scope"
            ))
        })?;
    if !indexed_issue_visible_in_scope(config, &indexed, scope) {
        return Err(MemoryError::InvalidInput(format!(
            "no capsule found for {issue_key} in the requested scope"
        )));
    }
    let mut related = Vec::new();
    let indexed_areas = indexed.areas_for_scope(config, scope);
    for candidate in scoped_issues(config, None, scope)?
        .into_iter()
        .filter(|issue| indexed_issue_visible_in_scope(config, issue, scope))
    {
        if candidate.issue_key == issue_key {
            continue;
        }
        let candidate_areas = candidate.areas_for_scope(config, scope);
        let overlap = candidate_areas
            .iter()
            .filter(|area| indexed_areas.contains(area))
            .count();
        if overlap > 0 {
            related.push((
                overlap,
                SearchResult {
                    issue_key: candidate.issue_key.clone(),
                    title: candidate.title.clone(),
                    capsule_path: PathBuf::from(display_capsule_path(config, &candidate, scope)),
                    areas: candidate_areas,
                    snippet: first_interesting_line(&candidate.body),
                },
            ));
        }
    }
    related.sort_by(|left, right| {
        right
            .0
            .cmp(&left.0)
            .then_with(|| left.1.issue_key.cmp(&right.1.issue_key))
    });
    Ok(related
        .into_iter()
        .take(limit.max(1))
        .map(|(_, result)| result)
        .collect())
}

pub fn related_by_area(
    config: &MemoryConfig,
    area: &str,
    limit: usize,
) -> Result<Vec<SearchResult>, MemoryError> {
    related_by_area_with_scope(config, area, limit, &MemoryScopeFilter::default())
}

pub fn related_by_area_with_scope(
    config: &MemoryConfig,
    area: &str,
    limit: usize,
    scope: &MemoryScopeFilter,
) -> Result<Vec<SearchResult>, MemoryError> {
    let area = slugify(area);
    let mut results = Vec::new();
    for candidate in scoped_issues(config, None, scope)?
        .into_iter()
        .filter(|issue| indexed_issue_visible_in_scope(config, issue, scope))
    {
        let areas = candidate.areas_for_scope(config, scope);
        if areas.iter().any(|candidate_area| candidate_area == &area) {
            results.push(SearchResult {
                issue_key: candidate.issue_key.clone(),
                title: candidate.title.clone(),
                capsule_path: PathBuf::from(display_capsule_path(config, &candidate, scope)),
                areas,
                snippet: first_interesting_line(&candidate.body),
            });
        }
    }
    results.sort_by(|left, right| left.issue_key.cmp(&right.issue_key));
    results.truncate(limit.max(1));
    Ok(results)
}

pub fn related_by_paths(
    config: &MemoryConfig,
    paths: &[PathBuf],
    limit: usize,
) -> Result<Vec<SearchResult>, MemoryError> {
    related_by_paths_with_scope(config, paths, limit, &MemoryScopeFilter::default())
}

pub fn related_by_paths_with_scope(
    config: &MemoryConfig,
    paths: &[PathBuf],
    limit: usize,
    scope: &MemoryScopeFilter,
) -> Result<Vec<SearchResult>, MemoryError> {
    related_by_paths_under(config, paths, limit, scope, scope)
}

fn related_by_paths_under(
    config: &MemoryConfig,
    paths: &[PathBuf],
    limit: usize,
    scope: &MemoryScopeFilter,
    grant: &MemoryScopeFilter,
) -> Result<Vec<SearchResult>, MemoryError> {
    let mut direct = Vec::new();
    let mut seen = BTreeSet::new();
    if let Some(db) = open_existing_index_read_only(config)? {
        for path in paths.iter().take(64) {
            let Some(path) = path.to_str() else { continue };
            if path.is_empty()
                || !Path::new(path)
                    .components()
                    .all(|c| matches!(c, std::path::Component::Normal(_)))
            {
                continue;
            }
            for row in db.read("MATCH (c:Capture)-[:TOUCHED]->(p:CodePath {path:$path}) WHERE c.active RETURN c.payload ORDER BY c.observed DESC,c.workKey",vec![("path",param(path))])?{
                let record:StoredCapture=serde_json::from_str(string_col(&row[0])?)?;
                let issue=record.issue;
                if !indexed_issue_matches_scope(config,&issue,scope)||!indexed_issue_matches_scope(config,&issue,grant)||!seen.insert(issue.issue_key.clone()){continue}
                direct.push(SearchResult{issue_key:issue.issue_key.clone(),title:issue.title.clone(),capsule_path:display_capsule_path(config,&issue,scope).into(),areas:issue.areas_for_scope(config,scope),snippet:format!("Changed {path}")});
                if direct.len()>=limit.max(1){return Ok(direct)}
            }
        }
    }
    let terms = paths
        .iter()
        .flat_map(|p| {
            p.components()
                .map(|c| c.as_os_str().to_string_lossy().into_owned())
        })
        .filter_map(|v| normalize_optional(&v))
        .collect::<Vec<_>>();
    let fallback = search_under(config, &terms.join(" "), limit, scope, grant)?;
    direct.extend(
        fallback
            .into_iter()
            .filter(|r| seen.insert(r.issue_key.clone())),
    );
    direct.truncate(limit.max(1));
    Ok(direct)
}

pub fn docs_for_area(config: &MemoryConfig, area: &str) -> Result<String, MemoryError> {
    docs_for_area_with_scope(config, area, &MemoryScopeFilter::default())
}

pub fn docs_for_area_with_scope(
    config: &MemoryConfig,
    area: &str,
    scope: &MemoryScopeFilter,
) -> Result<String, MemoryError> {
    let area = config.area_or_default(area);
    if !area.docs_target.exists() {
        return Err(MemoryError::InvalidInput(format!(
            "no topic doc exists for area `{}` at {}",
            area.slug,
            area.docs_target.display()
        )));
    }
    if docs_scope_requires_index_check(scope) {
        let mut scoped = scope.clone();
        scoped.area = Some(area.slug.clone());
        let issues = load_indexed_issues(config)?;
        let selected_repository = config
            .repository_sources
            .values()
            .find(|source| source.root == config.repo_root)
            .map(|source| source.repository_id.clone());
        if scoped.repo.is_none() {
            scoped.repo = selected_repository.clone();
        }
        // A topic document is a materialized aggregate. Determine every row
        // that contributes to this repository's copy before applying the
        // caller's project or authorization bounds; otherwise one authorized
        // row could be used as an existence gate for a document that also
        // contains unauthorized rows.
        let document_scope = MemoryScopeFilter {
            repo: scoped.repo.clone(),
            ..MemoryScopeFilter::default()
        };
        let area_issues = issues
            .iter()
            .filter(|issue| {
                issue
                    .areas_for_scope(config, &document_scope)
                    .iter()
                    .any(|candidate| candidate == &area.slug)
            })
            .collect::<Vec<_>>();
        let scoped_area_issues = selected_repository
            .as_deref()
            .map(|repository_id| {
                area_issues
                    .iter()
                    .copied()
                    .filter(|issue| {
                        let repository_scope = MemoryScopeFilter {
                            repo: Some(repository_id.to_string()),
                            ..MemoryScopeFilter::default()
                        };
                        indexed_issue_matches_scope(config, issue, &repository_scope)
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_else(|| area_issues.clone());
        if !scoped_area_issues
            .iter()
            .any(|issue| indexed_issue_matches_scope(config, issue, &scoped))
        {
            return Err(MemoryError::InvalidInput(format!(
                "no captured memory for area `{}` in the requested docs scope",
                area.slug
            )));
        }
        if (scope.project.is_some()
            || scope.project_set.is_some()
            || scope.authorized_repositories.is_some()
            || scope.authorized_work_items.is_some())
            && scoped_area_issues
                .iter()
                .any(|issue| !indexed_issue_matches_scope(config, issue, &scoped))
        {
            return Err(MemoryError::InvalidInput(format!(
                "topic doc for area `{}` contains memory outside the requested scope",
                area.slug
            )));
        }
    }
    read_to_string(&area.docs_target)
}

fn docs_scope_requires_index_check(scope: &MemoryScopeFilter) -> bool {
    scope.project_set.is_some()
        || scope.project.is_some()
        || scope.issue.is_some()
        || scope.milestone.is_some()
        || scope.repo.is_some()
        || scope.authorized_repositories.is_some()
        || scope.authorized_work_items.is_some()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MemoryContextOptions {
    pub issue: String,
    pub explicit_includes: Vec<String>,
    pub paths: Vec<PathBuf>,
    pub limit: usize,
    pub scope: MemoryScopeFilter,
}

impl MemoryContextOptions {
    pub fn for_issue(issue: impl Into<String>, limit: usize) -> Self {
        Self {
            issue: issue.into(),
            explicit_includes: Vec::new(),
            paths: Vec::new(),
            limit,
            scope: MemoryScopeFilter::default(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum ContextBucket {
    ExplicitIncludes,
    BlockingPredecessors,
    CompletedChildren,
    CompletedSiblings,
    PathMatches,
    AreaMatches,
}

impl ContextBucket {
    fn title(self) -> &'static str {
        match self {
            Self::ExplicitIncludes => "Explicit Includes",
            Self::BlockingPredecessors => "Blocking Predecessors",
            Self::CompletedChildren => "Completed Children",
            Self::CompletedSiblings => "Completed Siblings",
            Self::PathMatches => "Path Matches",
            Self::AreaMatches => "Area Matches",
        }
    }

    fn reason(self) -> &'static str {
        match self {
            Self::ExplicitIncludes => "explicit include",
            Self::BlockingPredecessors => "blocking predecessor",
            Self::CompletedChildren => "completed child",
            Self::CompletedSiblings => "completed sibling",
            Self::PathMatches => "path match",
            Self::AreaMatches => "area match",
        }
    }

    fn cap(self) -> usize {
        match self {
            Self::ExplicitIncludes => 12,
            Self::BlockingPredecessors => 12,
            Self::CompletedChildren => 12,
            Self::CompletedSiblings => 6,
            Self::PathMatches => 8,
            Self::AreaMatches => 8,
        }
    }

    fn ordered() -> [Self; 6] {
        [
            Self::ExplicitIncludes,
            Self::BlockingPredecessors,
            Self::CompletedChildren,
            Self::CompletedSiblings,
            Self::PathMatches,
            Self::AreaMatches,
        ]
    }
}

#[derive(Debug, Clone, Default)]
struct ContextCandidate {
    issue_key: String,
    reasons: BTreeSet<String>,
}

#[derive(Debug, Clone)]
struct SelectedContextBrief {
    bucket: ContextBucket,
    issue_key: String,
    title: String,
    reasons: Vec<String>,
    body: String,
}

pub fn context_for_issue(
    config: &MemoryConfig,
    source: &SourceFile,
    issue_key: &str,
    limit: usize,
) -> Result<String, MemoryError> {
    let options = MemoryContextOptions::for_issue(issue_key, limit);
    context_for_issue_with_options(config, source, &options)
}

pub fn context_for_issue_with_options(
    config: &MemoryConfig,
    source: &SourceFile,
    options: &MemoryContextOptions,
) -> Result<String, MemoryError> {
    context_for_issue_with_options_and_scope(config, source, options, &MemoryScopeFilter::default())
}

pub fn context_for_issue_with_options_and_scope(
    config: &MemoryConfig,
    source: &SourceFile,
    options: &MemoryContextOptions,
    scope: &MemoryScopeFilter,
) -> Result<String, MemoryError> {
    let issue_key = normalize_issue_key(&options.issue);
    let max_total = options.limit.clamp(1, 20);
    // Match both boundaries on the same owner before merging shared
    // work-item keys. This also applies to path hints and claim evidence.
    let scopes = [&options.scope, scope];
    let indexed_issues = scoped_issues_under(config, None, &scopes)?;
    let indexed_by_key = indexed_issues
        .iter()
        .map(|issue| (issue.issue_key.clone(), issue))
        .collect::<BTreeMap<_, _>>();
    let source_by_key = source
        .issues
        .iter()
        .map(|issue| (normalize_issue_key(&issue.identifier), issue))
        .collect::<BTreeMap<_, _>>();
    let current_issue = source_by_key.get(&issue_key).copied();
    let mut candidates = BTreeMap::<ContextBucket, Vec<ContextCandidate>>::new();
    let mut missing_capsules = Vec::<String>::new();

    for include in &options.explicit_includes {
        add_context_candidate(
            &mut candidates,
            ContextBucket::ExplicitIncludes,
            include,
            &issue_key,
            ContextBucket::ExplicitIncludes.reason(),
        );
    }

    if current_issue.is_none()
        && indexed_by_key.contains_key(&issue_key)
        && let Some(db) = open_existing_index_read_only(config)?
    {
        let rows=db.read("MATCH (w:WorkItem {id:$issue})-[e:DEPENDS_ON]->(b:WorkItem),(w)-[:HAS_CAPTURE]->(v:Capture) WHERE e.origin=v.id AND v.active RETURN DISTINCT b.id,v.payload ORDER BY b.id",vec![("issue",param(&issue_key))])?;
        for r in rows {
            let key = string_col(&r[0])?;
            let source: StoredCapture = serde_json::from_str(string_col(&r[1])?)?;
            if indexed_by_key.contains_key(key)
                && indexed_issue_matches_scope(config, &source.issue, scope)
                && indexed_issue_matches_scope(config, &source.issue, &options.scope)
            {
                add_context_candidate(
                    &mut candidates,
                    ContextBucket::BlockingPredecessors,
                    key,
                    &issue_key,
                    ContextBucket::BlockingPredecessors.reason(),
                );
            }
        }
    }
    if let Some(issue) = current_issue {
        for blocker in &issue.blocked_by {
            let blocker_key = normalize_issue_key(&blocker.identifier);
            add_context_candidate(
                &mut candidates,
                ContextBucket::BlockingPredecessors,
                &blocker_key,
                &issue_key,
                ContextBucket::BlockingPredecessors.reason(),
            );
            if !indexed_by_key.contains_key(&blocker_key) {
                missing_capsules.push(format!(
                    "- Blocking predecessor {blocker_key}: captured memory is missing."
                ));
            }
        }

        for child in &issue.children {
            let child_key = normalize_issue_key(&child.identifier);
            if link_is_completed(child) || indexed_by_key.contains_key(&child_key) {
                add_context_candidate(
                    &mut candidates,
                    ContextBucket::CompletedChildren,
                    &child_key,
                    &issue_key,
                    ContextBucket::CompletedChildren.reason(),
                );
            }
            if link_is_completed(child) && !indexed_by_key.contains_key(&child_key) {
                missing_capsules.push(format!(
                    "- Completed child {child_key}: captured memory is missing."
                ));
            }
        }

        if let Some(parent_key) = issue
            .parent
            .as_ref()
            .map(|parent| normalize_issue_key(&parent.identifier))
            && let Some(parent) = source_by_key.get(&parent_key).copied()
        {
            for sibling in &parent.children {
                let sibling_key = normalize_issue_key(&sibling.identifier);
                if sibling_key == issue_key {
                    continue;
                }
                if link_is_completed(sibling) || indexed_by_key.contains_key(&sibling_key) {
                    add_context_candidate(
                        &mut candidates,
                        ContextBucket::CompletedSiblings,
                        &sibling_key,
                        &issue_key,
                        ContextBucket::CompletedSiblings.reason(),
                    );
                }
            }
        }

        let current_areas = canonical_issue_area_slugs(config, issue);
        for indexed in &indexed_issues {
            if indexed.issue_key == issue_key {
                continue;
            }
            if indexed
                .areas_for_scope(config, &options.scope)
                .iter()
                .any(|area| current_areas.contains(area))
            {
                add_context_candidate(
                    &mut candidates,
                    ContextBucket::AreaMatches,
                    &indexed.issue_key,
                    &issue_key,
                    ContextBucket::AreaMatches.reason(),
                );
            }
        }
    }

    if !options.paths.is_empty() {
        for result in related_by_paths_under(
            config,
            &options.paths,
            ContextBucket::PathMatches.cap(),
            &options.scope,
            scope,
        )? {
            add_context_candidate(
                &mut candidates,
                ContextBucket::PathMatches,
                &result.issue_key,
                &issue_key,
                ContextBucket::PathMatches.reason(),
            );
        }
    }

    let mut selected = Vec::<SelectedContextBrief>::new();
    let mut emitted = BTreeSet::<String>::new();
    let mut documentation_paths = BTreeSet::<String>::new();
    for bucket in ContextBucket::ordered() {
        let Some(bucket_candidates) = candidates.get(&bucket) else {
            continue;
        };
        let mut bucket_count = 0;
        for candidate in bucket_candidates {
            if selected.len() >= max_total || bucket_count >= bucket.cap() {
                break;
            }
            if !emitted.insert(candidate.issue_key.clone()) {
                continue;
            }
            let Some(indexed) = indexed_by_key.get(&candidate.issue_key) else {
                continue;
            };
            if !indexed_issue_matches_scope(config, indexed, &options.scope) {
                continue;
            }
            let (body, docs) = strip_documentation_impact_section(&render_indexed_brief(
                config,
                indexed,
                &options.scope,
            ));
            documentation_paths.extend(docs);
            selected.push(SelectedContextBrief {
                bucket,
                issue_key: indexed.issue_key.clone(),
                title: indexed.title.clone(),
                reasons: context_reasons(&candidates, &candidate.issue_key),
                body,
            });
            bucket_count += 1;
        }
    }

    let reviewed = guidance_under(
        config,
        &scopes,
        &selected.iter().map(|b| b.issue_key.clone()).collect(),
    )?;
    // Reserve at most 800 UTF-8 bytes for extra guidance. This is also a
    // conservative upper bound for byte-fallback tokenizers.
    let mut remaining = 800usize;
    for item in &mut selected {
        if let Some(lines) = reviewed.get(&item.issue_key) {
            for line in lines {
                let extra = format!("Reviewed guidance\n{line}\n\n");
                if extra.len() <= remaining {
                    remaining -= extra.len();
                    item.body.insert_str(0, &extra);
                }
            }
        }
    }
    Ok(render_memory_context(
        &issue_key,
        current_issue,
        &selected,
        &missing_capsules,
        &documentation_paths,
    ))
}

fn context_reasons(
    candidates: &BTreeMap<ContextBucket, Vec<ContextCandidate>>,
    issue_key: &str,
) -> Vec<String> {
    let mut reasons = BTreeSet::new();
    for bucket_candidates in candidates.values() {
        for candidate in bucket_candidates {
            if candidate.issue_key == issue_key {
                reasons.extend(candidate.reasons.iter().cloned());
            }
        }
    }
    reasons.into_iter().collect()
}

fn add_context_candidate(
    candidates: &mut BTreeMap<ContextBucket, Vec<ContextCandidate>>,
    bucket: ContextBucket,
    issue_key: &str,
    current_issue_key: &str,
    reason: &str,
) {
    let issue_key = normalize_issue_key(issue_key);
    if issue_key.is_empty() || issue_key == current_issue_key {
        return;
    }
    let bucket_candidates = candidates.entry(bucket).or_default();
    if let Some(candidate) = bucket_candidates
        .iter_mut()
        .find(|candidate| candidate.issue_key == issue_key)
    {
        candidate.reasons.insert(reason.to_string());
        return;
    }
    bucket_candidates.push(ContextCandidate {
        issue_key,
        reasons: BTreeSet::from([reason.to_string()]),
    });
}

fn canonical_issue_area_slugs(config: &MemoryConfig, issue: &IssueEvidence) -> BTreeSet<String> {
    let labels = normalize_list(issue.labels.clone());
    let mut areas = BTreeSet::new();
    for label in &labels {
        if let Some(area) = canonical_area_label_slug(label) {
            areas.insert(area);
        }
    }
    for (slug, area) in &config.areas {
        if labels.iter().any(|label| area_alias_matches(area, label)) {
            areas.insert(slug.clone());
        }
    }
    areas
}

fn link_is_completed(link: &IssueLinkEvidence) -> bool {
    link.state
        .as_deref()
        .and_then(normalize_optional)
        .is_some_and(|state| {
            matches!(
                state.to_ascii_lowercase().as_str(),
                "done" | "completed" | "closed" | "cancelled" | "canceled" | "duplicate"
            )
        })
}

fn strip_documentation_impact_section(markdown: &str) -> (String, Vec<String>) {
    let mut output = String::new();
    let mut docs = Vec::new();
    let mut in_documentation = false;

    for line in markdown.lines() {
        let trimmed = line.trim();
        if trimmed.eq_ignore_ascii_case("## Documentation impact") {
            in_documentation = true;
            continue;
        }
        if in_documentation && trimmed.starts_with("## ") {
            in_documentation = false;
        }
        if in_documentation {
            if let Some(path) = trimmed.strip_prefix("- ").and_then(normalize_optional) {
                docs.push(path);
            }
            continue;
        }
        output.push_str(line);
        output.push('\n');
    }

    (output.trim_end().to_string() + "\n", docs)
}

fn valid_dependency_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= 80
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
}

/// Only emit identifiers present in the current grant. A revoked dependency
/// must never echo content or even an identifier from the older artifact.
pub fn dependency_delta(previous: &str, current: &str) -> String {
    fn revisions(text: &str) -> BTreeMap<&str, &str> {
        let Some((_, block)) = text.split_once("\n## Dependency revisions\n\n") else {
            return BTreeMap::new();
        };
        block
            .lines()
            .take_while(|line| line.starts_with("- "))
            .filter_map(|line| {
                let (key, stamp) = line[2..].split_once(' ')?;
                (valid_dependency_key(key)
                    && (stamp == "unavailable"
                        || stamp.len() == 64 && stamp.bytes().all(|b| b.is_ascii_hexdigit())))
                .then_some((key, stamp))
            })
            .collect()
    }
    let old = revisions(previous);
    let new = revisions(current);
    let mut out = String::new();
    if old.keys().any(|k| !new.contains_key(k)) {
        out.push_str("\nDiscard guidance for dependencies absent from the current context.");
    }
    for (key, stamp) in new {
        if old.get(key) == Some(&stamp) {
            continue;
        }
        let state = if stamp == "unavailable" {
            "unavailable, discard older advice"
        } else {
            "updated"
        };
        let message = format!("\nDependency {key} {state}.");
        if out.len() + message.len() > 600 {
            out.push_str("\nAdditional dependencies changed.");
            break;
        }
        out.push_str(&message);
    }
    if !out.is_empty() {
        out.push_str(" Read the refreshed memory-context.md before editing.");
    }
    out
}

fn render_memory_context(
    issue_key: &str,
    current_issue: Option<&IssueEvidence>,
    selected: &[SelectedContextBrief],
    missing_capsules: &[String],
    documentation_paths: &BTreeSet<String>,
) -> String {
    let mut output = String::new();
    output.push_str(&format!("# Memory Context: {issue_key}\n\n"));
    output.push_str(
        "This is pre-implementation guidance assembled from completed captured memory. It intentionally excludes any capsule for the current issue.\n\n",
    );
    // Keep revision stamps before any untrusted Markdown. They cover the
    // scoped, rendered brief, including accepted claims and withdrawals.
    if let Some(issue) = current_issue {
        if !issue.blocked_by.is_empty() {
            output.push_str("## Dependency revisions\n\n");
            for link in &issue.blocked_by {
                let key = normalize_issue_key(&link.identifier);
                if !valid_dependency_key(&key) {
                    continue;
                }
                let stamp = selected
                    .iter()
                    .find(|b| b.issue_key == key)
                    .map(|b| format!("{:x}", Sha256::digest(b.body.as_bytes())))
                    .unwrap_or_else(|| "unavailable".to_owned());
                output.push_str(&format!("- {key} {stamp}\n"));
            }
            output.push_str("\nRecheck pending dependencies with memory.context before editing. Verify handoffs against the current checkout.\n\n");
        }
        output.push_str(&format!("## Current Issue\n\n{}\n\n", issue_title(issue)));
        if let Some(description) = issue.description.as_deref().and_then(normalize_optional) {
            output.push_str(&format!("{}\n\n", summarize_text(&description, 600)));
        }
    }

    if selected.is_empty() {
        output.push_str("## Selected Memory\n\n- No deterministic captured memory found.\n\n");
    } else {
        for bucket in ContextBucket::ordered() {
            let bucket_briefs = selected
                .iter()
                .filter(|brief| brief.bucket == bucket)
                .collect::<Vec<_>>();
            if bucket_briefs.is_empty() {
                continue;
            }
            output.push_str(&format!("## {}\n\n", bucket.title()));
            for brief in bucket_briefs {
                output.push_str(&format!("### {}: {}\n\n", brief.issue_key, brief.title));
                output.push_str(&format!("- Reasons: {}\n\n", brief.reasons.join(", ")));
                output.push_str(&brief.body);
                if !brief.body.ends_with("\n\n") {
                    output.push('\n');
                }
            }
        }
    }

    if !missing_capsules.is_empty() {
        output.push_str("## Missing Captures\n\n");
        for line in missing_capsules {
            output.push_str(line);
            output.push('\n');
        }
        output.push('\n');
    }

    output.push_str("## Guidance\n\n");
    output.push_str("- Treat memory as context, not as authority over current code.\n");
    output.push_str("- Inspect referenced docs and current files before editing.\n");
    output.push_str(
        "- Re-run `opensymphony memory context --paths ... --include-code-intel` after file discovery.\n",
    );
    output.push_str("- Use `opensymphony debug ");
    output.push_str(issue_key);
    output.push_str("` only when the original agent conversation is needed.\n");

    if !documentation_paths.is_empty() {
        output.push_str("\n## Documentation impact\n\n");
        for path in documentation_paths {
            output.push_str(&format!("- {path}\n"));
        }
    }

    output
}

pub fn status(
    config: &MemoryConfig,
    selection: &IssueSelection,
) -> Result<StatusReport, MemoryError> {
    status_with_scope(config, selection, &MemoryScopeFilter::default())
}

pub fn status_with_scope(
    config: &MemoryConfig,
    selection: &IssueSelection,
    scope: &MemoryScopeFilter,
) -> Result<StatusReport, MemoryError> {
    let mut issues = scoped_issues(config, None, scope)?;
    if let Some(area) = selection.area.as_ref().map(|area| slugify(area)) {
        issues.retain(|issue| issue.areas_for_scope(config, scope).contains(&area));
    }
    if let Some(milestone) = selection
        .milestone
        .as_ref()
        .and_then(|value| normalize_optional(value))
    {
        issues.retain(|issue| issue.milestone.as_deref() == Some(milestone.as_str()));
    }

    let warning_count = issues.iter().map(|issue| issue.warning_count).sum();
    let docs_pending_count = issues
        .iter()
        .filter(|issue| issue.docs_sync_status == "pending")
        .count();
    let status_issues = issues
        .into_iter()
        .map(|issue| {
            let areas = issue.areas_for_scope(config, scope);
            let capsule_path = PathBuf::from(display_capsule_path(config, &issue, scope));
            StatusIssue {
                issue_key: issue.issue_key,
                title: issue.title,
                state: issue.state,
                milestone: issue.milestone,
                capsule_path,
                visibility: issue.visibility,
                areas,
                docs_sync_status: issue.docs_sync_status,
                warning_count: issue.warning_count,
            }
        })
        .collect::<Vec<_>>();

    Ok(StatusReport {
        issue_count: status_issues.len(),
        warning_count,
        docs_pending_count,
        issues: status_issues,
    })
}

fn indexed_issue_matches_scope(
    config: &MemoryConfig,
    issue: &IndexedIssue,
    scope: &MemoryScopeFilter,
) -> bool {
    if let Some(max_visibility) = scope.max_visibility
        && max_visibility == MemoryVisibility::Public
        && issue.visibility != MemoryVisibility::Public
    {
        return false;
    }
    if let Some(authorized_repositories) = &scope.authorized_repositories
        && !indexed_issue_matches_authorized_repositories(issue, authorized_repositories)
    {
        return false;
    }
    if let Some(authorized_work_items) = &scope.authorized_work_items
        && !indexed_issue_matches_authorized_work_items(issue, authorized_work_items)
    {
        return false;
    }
    if let Some(issue_key) = scope.issue.as_ref().map(|issue| normalize_issue_key(issue))
        && issue.issue_key != issue_key
    {
        return false;
    }
    let requested_repo = scope
        .repo
        .as_ref()
        .and_then(|value| normalize_optional(value));
    for (kind, requested) in [
        (KnowledgeScopeKind::ProjectSet, scope.project_set.as_ref()),
        (KnowledgeScopeKind::Project, scope.project.as_ref()),
    ] {
        if let Some(requested) = requested.and_then(|value| normalize_optional(value))
            && !issue_scope_matches_request(
                config,
                issue,
                requested_repo.as_deref(),
                kind,
                &requested,
                scope.project_id_only,
            )
        {
            return false;
        }
    }
    if let Some(milestone) = scope
        .milestone
        .as_ref()
        .and_then(|value| normalize_optional(value))
        && issue.milestone.as_deref() != Some(milestone.as_str())
    {
        return false;
    }
    if let Some(project_set) = scope
        .project_set
        .as_ref()
        .and_then(|value| normalize_optional(value))
        && !indexed_issue_matches_scope_ref(issue, KnowledgeScopeKind::ProjectSet, &project_set)
    {
        return false;
    }
    if let Some(project) = scope
        .project
        .as_ref()
        .and_then(|value| normalize_optional(value))
        && !indexed_issue_matches_project(issue, &project, scope.project_id_only)
    {
        return false;
    }
    if let Some(area) = scope.area.as_ref().map(|area| slugify(area))
        && !issue.areas_for_scope(config, scope).contains(&area)
    {
        return false;
    }
    if let Some(repo) = scope
        .repo
        .as_ref()
        .and_then(|value| normalize_optional(value))
        && !indexed_issue_matches_repo(config, issue, &repo)
    {
        return false;
    }
    true
}

fn indexed_issue_matches_authorized_work_items(
    issue: &IndexedIssue,
    authorized_work_items: &BTreeSet<String>,
) -> bool {
    if authorized_work_items.is_empty() {
        return false;
    }
    std::iter::once(issue.issue_key.as_str())
        .chain(
            issue
                .scope_refs
                .iter()
                .filter(|scope| scope.kind == KnowledgeScopeKind::WorkItem)
                .map(|scope| scope.id.as_str()),
        )
        .all(|work_item| {
            authorized_work_items
                .iter()
                .any(|authorized| authorized.eq_ignore_ascii_case(work_item))
        })
}

fn indexed_issue_matches_authorized_repositories(
    issue: &IndexedIssue,
    authorized_repositories: &BTreeSet<String>,
) -> bool {
    if authorized_repositories.is_empty() {
        return false;
    }
    let mut repositories = issue
        .source_refs
        .iter()
        .filter_map(|source| source.repo_id.as_deref())
        .collect::<BTreeSet<_>>();
    repositories.extend(
        issue
            .scope_refs
            .iter()
            .filter(|scope| scope.kind == KnowledgeScopeKind::Repository)
            .map(|scope| scope.id.as_str()),
    );
    !repositories.is_empty()
        && repositories.iter().all(|repository| {
            authorized_repositories.contains(*repository)
                || repository
                    .rsplit_once('@')
                    .is_some_and(|(base, _)| authorized_repositories.contains(base))
        })
}

fn indexed_issue_matches_project(
    issue: &IndexedIssue,
    project: &str,
    project_id_only: bool,
) -> bool {
    let has_explicit_project_scope = issue
        .scope_refs
        .iter()
        .any(|scope| scope.kind == KnowledgeScopeKind::Project);
    has_explicit_project_scope
        && issue.scope_refs.iter().any(|scope| {
            scope.kind == KnowledgeScopeKind::Project
                && scope_ref_matches(scope, project, project_id_only)
        })
}

fn indexed_issue_matches_scope_ref(
    issue: &IndexedIssue,
    kind: KnowledgeScopeKind,
    expected: &str,
) -> bool {
    issue.scope_refs.iter().any(|scope| {
        scope.kind == kind
            && (scope.id.eq_ignore_ascii_case(expected)
                || scope
                    .label
                    .as_deref()
                    .is_some_and(|label| label.eq_ignore_ascii_case(expected)))
    })
}

fn issue_scope_matches_request(
    config: &MemoryConfig,
    issue: &IndexedIssue,
    repository_id: Option<&str>,
    kind: KnowledgeScopeKind,
    requested: &str,
    project_id_only: bool,
) -> bool {
    if let Some(repository_id) = repository_id {
        let owned_scopes = issue
            .source_scope_refs
            .iter()
            .filter(|(source_id, _)| {
                issue_source_belongs_to_repository(issue, source_id, repository_id)
            })
            .flat_map(|(_, scopes)| scopes.iter())
            .collect::<Vec<_>>();
        if !owned_scopes.is_empty() {
            return owned_scopes.iter().any(|scope| {
                scope.kind == kind
                    && scope_ref_matches(
                        scope,
                        requested,
                        kind == KnowledgeScopeKind::Project && project_id_only,
                    )
            });
        }
        if let Some(source) = config.repository_sources.get(repository_id)
            && kind == KnowledgeScopeKind::Project
            && !source.project_scope_ids.is_empty()
        {
            return source
                .project_scope_ids
                .iter()
                .any(|id| id.eq_ignore_ascii_case(requested))
                && issue.scope_refs.iter().any(|scope| {
                    scope.kind == kind
                        && scope_ref_matches(
                            scope,
                            requested,
                            kind == KnowledgeScopeKind::Project && project_id_only,
                        )
                });
        }
    }
    issue.scope_refs.iter().any(|scope| {
        scope.kind == kind
            && scope_ref_matches(
                scope,
                requested,
                kind == KnowledgeScopeKind::Project && project_id_only,
            )
    })
}

fn scope_ref_matches(scope: &KnowledgeScope, requested: &str, id_only: bool) -> bool {
    scope.id.eq_ignore_ascii_case(requested)
        || (!id_only
            && scope
                .label
                .as_deref()
                .is_some_and(|label| label.eq_ignore_ascii_case(requested)))
}

fn issue_source_belongs_to_repository(
    issue: &IndexedIssue,
    source_id: &str,
    repository_id: &str,
) -> bool {
    source_id == format!("__live_capture__:{repository_id}")
        || source_id.starts_with(&format!("{repository_id}:"))
        || issue.source_refs.iter().any(|source| {
            source.repo_id.as_deref() == Some(repository_id)
                && (source.registration_source_id.as_deref() == Some(source_id)
                    || source.id == source_id)
        })
}

fn indexed_issue_visible_in_scope(
    config: &MemoryConfig,
    issue: &IndexedIssue,
    scope: &MemoryScopeFilter,
) -> bool {
    indexed_issue_matches_scope(config, issue, scope)
}

fn indexed_issue_matches_repo(config: &MemoryConfig, issue: &IndexedIssue, repo: &str) -> bool {
    if issue
        .scope_refs
        .iter()
        .any(|scope| scope.kind == KnowledgeScopeKind::Repository)
    {
        return indexed_issue_matches_scope_ref(issue, KnowledgeScopeKind::Repository, repo);
    }
    if !Path::new(repo).is_absolute() && repo.contains(':') {
        return false;
    }
    if issue.changed_files.is_empty() {
        return true;
    }
    let Some(repo) = repo_scope_prefix(config, repo) else {
        // Canonical repository IDs are durable identities, not filesystem
        // prefixes. Legacy capsules without explicit repository scope were
        // rejected above so they cannot bypass a worker's repository grant.
        return true;
    };
    if issue
        .scope_refs
        .iter()
        .any(|scope| scope.kind == KnowledgeScopeKind::Repository && scope.id == repo)
    {
        return true;
    }
    if repo.is_empty() || repo == "." {
        return true;
    }
    issue.changed_files.iter().any(|path| {
        let path = path.to_string_lossy();
        path == repo || path.starts_with(&format!("{repo}/"))
    })
}

fn repo_scope_prefix(config: &MemoryConfig, repo: &str) -> Option<String> {
    let path = PathBuf::from(repo);
    if !path.is_absolute() && repo.contains(':') {
        return None;
    }
    let relative = if path.is_absolute() {
        path.strip_prefix(&config.repo_root)
            .map(Path::to_path_buf)
            .unwrap_or(path)
    } else {
        path
    };
    relative
        .components()
        .map(|component| component.as_os_str().to_string_lossy().to_string())
        .filter(|component| component != ".")
        .collect::<Vec<_>>()
        .join("/")
        .into()
}

pub fn lint(config: &MemoryConfig, public_docs: bool) -> Result<LintReport, MemoryError> {
    let mut findings = Vec::new();
    let issues = load_indexed_issues(config)?;
    for issue in &issues {
        if issue.warning_count > 0 {
            findings.push(LintFinding {
                severity: LintSeverity::Warn,
                path: Some(issue.capsule_path.clone()),
                message: format!(
                    "{} has {} unresolved capture warning(s)",
                    issue.issue_key, issue.warning_count
                ),
                next_command: Some(format!("opensymphony memory show {}", issue.issue_key)),
            });
        }
        if issue.areas().is_empty() {
            findings.push(LintFinding {
                severity: LintSeverity::Error,
                path: Some(issue.capsule_path.clone()),
                message: format!("{} has no learned memory area", issue.issue_key),
                next_command: Some(format!(
                    "opensymphony memory capture {} --force",
                    issue.issue_key
                )),
            });
        }
    }

    if public_docs && config.docs.deny_private_links {
        for area in all_known_areas(config, &issues) {
            let path = area.docs_target;
            if !path.exists() {
                continue;
            }
            let contents = read_to_string(&path)?;
            if contains_private_memory_link(&markdown_visible_text(&contents)) {
                findings.push(LintFinding {
                    severity: LintSeverity::Error,
                    path: Some(path),
                    message: "public docs contain a private memory path".to_string(),
                    next_command: Some("opensymphony memory sync-docs".to_string()),
                });
            }
        }
    }

    Ok(LintReport { findings })
}
