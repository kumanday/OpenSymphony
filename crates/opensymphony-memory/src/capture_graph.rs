#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredCapture {
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    recovered: Vec<SourceExcerpt>,
    issue: IndexedIssue,
    prs: Vec<PullRequestEvidence>,
    blocked_by: Vec<String>,
}
impl StoredCapture {
    fn insert(&self, c: &Session<'_>, owner: &str, repo: &str) -> Result<(), MemoryError> {
        let issue = &self.issue;
        let key = &issue.issue_key;
        let id = keyed_id(&[owner, &issue.concept_id, &issue.source_hash]);
        let active = run_query(
            c,
            "MATCH (v:Capture {workKey:$key}) WHERE v.active RETURN v.owner,v.payload",
            vec![("key", param(key))],
        )?;
        for row in active {
            let existing_owner = string_col(&row[0])?;
            if existing_owner == owner {
                continue;
            }
            let existing: Self = serde_json::from_str(string_col(&row[1])?)?;
            if existing.issue.title != issue.title
                || existing.issue.visibility != issue.visibility
                || live_capture_payload_body(&existing.issue.body)
                    != live_capture_payload_body(&issue.body)
            {
                return Err(MemoryError::InvalidInput(format!(
                    "conflicting payload for registered memory source {key}"
                )));
            }
        }
        run_query(
            c,
            "MATCH (v:Capture {owner:$owner,workKey:$key}) WHERE v.active SET v.active=false",
            vec![("owner", param(owner)), ("key", param(key))],
        )?;
        run_query(c,"MERGE (s:Source {id:$owner}) ON CREATE SET s.repository=$repo
            MERGE (w:WorkItem {id:$key})
            MERGE (v:Capture {id:$id}) ON CREATE SET v.archived=false, v.observed=$observed
            SET v.owner=$owner, v.workKey=$key, v.concept=$concept, v.digest=$digest, v.payload=$payload, v.active=true
            MERGE (s)-[:OWNS]->(v) MERGE (w)-[:HAS_CAPTURE]->(v)",
            vec![("owner",param(owner)),("repo",param(repo)),("key",param(key)),("id",param(&id)),
            ("concept",param(&issue.concept_id)),("digest",param(&issue.source_hash)),("observed",param(&issue.captured_at)),
            ("payload",param(serde_json::to_string(self)?))])?;
        for area in &issue.areas {
            run_query(
                c,
                "MATCH (v:Capture {id:$id})
                MERGE (t:Topic {id:$topic}) ON CREATE SET t.owner=$owner,t.area=$area
                MERGE (t)-[:COVERS]->(v)",
                vec![
                    ("id", param(&id)),
                    ("owner", param(owner)),
                    ("area", param(area)),
                    ("topic", param(keyed_id(&[owner, area]))),
                ],
            )?;
        }
        if let Some((_, section)) = issue.body.split_once("\n## Engineering handoff\n") {
            for note in split_handoff(&format!("### Engineering handoff\n{section}")).entries {
                run_query(
                    c,
                    "MATCH (v:Capture {id:$id}) MERGE (h:Handoff {id:$note}) ON CREATE SET h.situation=$situation,h.finding=$finding,h.rationale=$reason,h.nextCheck=$next,h.citation=$citation MERGE (v)-[:OFFERS]->(h)",
                    vec![
                        ("id", param(&id)),
                        ("note", param(keyed_id(&[&id, &note.markdown()]))),
                        ("situation", param(&note.situation)),
                        ("finding", param(&note.finding)),
                        (
                            "reason",
                            param(note.rationale.as_deref().unwrap_or_default()),
                        ),
                        ("next", param(&note.next_check)),
                        ("citation", param(&note.citation)),
                    ],
                )?;
            }
        }
        if !repo.is_empty() {
            let paths = issue
                .changed_files
                .iter()
                .filter_map(|path| {
                    if !path
                        .components()
                        .all(|p| matches!(p, std::path::Component::Normal(_)))
                    {
                        return None;
                    }
                    let name = path.to_str()?;
                    Some(Param::List(
                        lbug::LogicalType::String,
                        vec![param(keyed_id(&[repo, name])), param(name)],
                    ))
                })
                .collect::<Vec<_>>();
            for page in paths.chunks(128) {
                run_query(
                    c,
                    "UNWIND $paths AS x MATCH (v:Capture {id:$id}) MERGE (f:CodePath {id:x[1]}) ON CREATE SET f.repository=$repo,f.path=x[2] MERGE (v)-[:TOUCHED]->(f)",
                    vec![
                        ("id", param(&id)),
                        ("repo", param(repo)),
                        (
                            "paths",
                            Param::List(
                                lbug::LogicalType::List {
                                    child_type: Box::new(lbug::LogicalType::String),
                                },
                                page.to_vec(),
                            ),
                        ),
                    ],
                )?;
            }
        }
        for evidence in &self.recovered {
            let data = serde_json::to_string(evidence)?;
            let pid = keyed_id(&[&id, &data]);
            run_query(c,"MATCH (v:Capture {id:$id}) MERGE (p:Evidence {id:$pid})
                ON CREATE SET p.locator=$url,p.revision=$sha,p.repository=$repo,p.payload=$data
                MERGE (v)-[:HAS_EXCERPT]->(p)", vec![
                ("id",param(&id)), ("pid",param(pid)), ("repo",param(repo)),
                ("url",param(&evidence.locator)), ("sha",param(&evidence.revision)), ("data",param(data))
            ])?;
        }
        for blocker in &self.blocked_by {
            run_query(
                c,
                "MATCH (w:WorkItem {id:$key}) MERGE (b:WorkItem {id:$other}) MERGE (w)-[:DEPENDS_ON {origin:$id}]->(b)",
                vec![
                    ("key", param(key)),
                    ("other", param(normalize_issue_key(blocker))),
                    ("id", param(&id)),
                ],
            )?;
        }
        for pr in &self.prs {
            let json = serde_json::to_string(pr)?;
            let pid = keyed_id(&[repo, &pr.number.to_string(), &sha256_hex(&json)]);
            run_query(
                c,
                "MATCH (v:Capture {id:$id}) MERGE (p:Evidence {id:$pid}) SET p.repository=$repo,p.locator=$url,p.revision=$sha,p.payload=$data MERGE (v)-[:CITES]->(p)",
                vec![
                    ("id", param(&id)),
                    ("pid", param(pid)),
                    ("repo", param(repo)),
                    ("url", param(pr.url.as_deref().unwrap_or_default())),
                    ("sha", param(pr.merge_sha.as_deref().unwrap_or_default())),
                    ("data", param(json)),
                ],
            )?;
        }
        Ok(())
    }
}
fn update_captures(
    config: &MemoryConfig,
    mut update: impl FnMut(&mut StoredCapture) -> bool,
) -> Result<(), MemoryError> {
    try_update_captures(config, |capture| Ok(update(capture)))
}
fn try_update_captures(
    config: &MemoryConfig,
    mut update: impl FnMut(&mut StoredCapture) -> Result<bool, MemoryError>,
) -> Result<(), MemoryError> {
    open_index(config)?.write(|c| {
        for r in run_query(
            c,
            "MATCH (v:Capture) WHERE v.active RETURN v.id,v.payload",
            vec![],
        )? {
            let mut data: StoredCapture = serde_json::from_str(string_col(&r[1])?)?;
            if update(&mut data)? {
                run_query(
                    c,
                    "MATCH (v:Capture {id:$id}) SET v.payload=$payload",
                    vec![
                        ("id", r[0].clone()),
                        ("payload", param(serde_json::to_string(&data)?)),
                    ],
                )?;
            }
        }
        Ok(())
    })
}
fn load_captures(
    config: &MemoryConfig,
    key: Option<&str>,
) -> Result<Vec<StoredCapture>, MemoryError> {
    let Some(store) = open_existing_index_read_only(config)? else {
        return Ok(vec![]);
    };
    let rows = if let Some(key) = key {
        store.read("MATCH (:WorkItem {id:$k})-[:HAS_CAPTURE]->(v:Capture) WHERE v.active RETURN v.payload ORDER BY v.owner",vec![("k",param(key))])?
    } else {
        store.read(
            "MATCH (v:Capture) WHERE v.active RETURN v.payload ORDER BY v.workKey,v.owner",
            vec![],
        )?
    };
    decode_rows(rows)
}
fn project_captures(captures: Vec<StoredCapture>) -> Vec<IndexedIssue> {
    let mut issues = BTreeMap::<String, IndexedIssue>::new();
    for capture in captures {
        let next = capture.issue;
        if let Some(i) = issues.get_mut(&next.issue_key) {
            for s in next.scope_refs {
                if !i.scope_refs.contains(&s) {
                    i.scope_refs.push(s)
                }
            }
            for s in next.source_refs {
                if !i.source_refs.contains(&s) {
                    i.source_refs.push(s)
                }
            }
            for a in next.areas {
                if !i.areas.contains(&a) {
                    i.areas.push(a)
                }
            }
            for (a, ids) in next.area_source_ids {
                i.area_source_ids.entry(a).or_default().extend(ids)
            }
            i.source_scope_refs.extend(next.source_scope_refs);
            for f in next.changed_files {
                if !i.changed_files.contains(&f) {
                    i.changed_files.push(f)
                }
            }
        } else {
            issues.insert(next.issue_key.clone(), next);
        }
    }
    issues.into_values().collect()
}
fn load_indexed_issues(config: &MemoryConfig) -> Result<Vec<IndexedIssue>, MemoryError> {
    Ok(project_captures(load_captures(config, None)?))
}
// Apply every grant to each owner's evidence before combining identical
// concepts. An invisible sibling cannot contribute a path, area or citation.
fn scoped_issues(
    config: &MemoryConfig,
    key: Option<&str>,
    scope: &MemoryScopeFilter,
) -> Result<Vec<IndexedIssue>, MemoryError> {
    scoped_issues_under(config, key, &[scope])
}

fn scoped_issues_under(
    config: &MemoryConfig,
    key: Option<&str>,
    scopes: &[&MemoryScopeFilter],
) -> Result<Vec<IndexedIssue>, MemoryError> {
    let mut records = load_captures(config, key)?;
    records.retain(|r| {
        scopes
            .iter()
            .all(|scope| indexed_issue_matches_scope(config, &r.issue, scope))
    });
    Ok(project_captures(records))
}
#[cfg(test)]
fn find_indexed_issue(
    config: &MemoryConfig,
    key: &str,
) -> Result<Option<IndexedIssue>, MemoryError> {
    Ok(
        project_captures(load_captures(config, Some(&normalize_issue_key(key)))?)
            .into_iter()
            .next(),
    )
}
fn load_pull_requests_by_issue(
    config: &MemoryConfig,
) -> Result<BTreeMap<String, Vec<PullRequestEvidence>>, MemoryError> {
    let Some(db) = open_existing_index_read_only(config)? else {
        return Ok(BTreeMap::new());
    };
    let mut result = BTreeMap::new();
    for row in db.read("MATCH (v:Capture)-[:CITES]->(p:Evidence) WHERE v.active RETURN DISTINCT v.workKey,p.payload",vec![])?{
    let prs=result.entry(string_col(&row[0])?.to_owned()).or_insert_with(Vec::new);
    let pr:PullRequestEvidence=serde_json::from_str(string_col(&row[1])?)?;
    if !prs.contains(&pr){prs.push(pr);}
 }
    for prs in result.values_mut() {
        prs.sort_by_key(|p| p.number);
    }
    Ok(result)
}
fn preflight_capture_plan(config: &MemoryConfig, plan: &CapturePlan) -> Result<(), MemoryError> {
    let owner = live_capture_owner(config.default_repository_id.as_deref());
    for p in &plan.selected {
        for old in load_captures(config, Some(&normalize_issue_key(&p.issue.identifier)))? {
            if old.issue.source_scope_refs.keys().any(|k| k != &owner)
                && (old.issue.title != issue_title(&p.issue)
                    || old.issue.visibility != config.visibility
                    || live_capture_payload_body(&old.issue.body)
                        != live_capture_payload_body(&render_issue_capsule(config, p)?))
            {
                return Err(MemoryError::InvalidInput(format!(
                    "conflicting live capture payload for registered memory source {}",
                    p.issue.identifier
                )));
            }
        }
    }
    Ok(())
}
fn mark_docs_synced(config: &MemoryConfig, plan: &DocsSyncPlan) -> Result<(), MemoryError> {
    update_captures(config, |capture| {
        if capture.issue.docs_sync_status == "synced"
            || !plan.fully_synced.contains(&capture.issue.issue_key)
            || !plan.selected_issue_keys.contains(&capture.issue.issue_key)
        {
            return false;
        }
        capture.issue.docs_sync_status = "synced".into();
        true
    })
}
