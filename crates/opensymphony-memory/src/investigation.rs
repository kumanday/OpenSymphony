/// A small, private, scheduler-owned observation. No prompts, credentials,
/// workspace paths or tracker descriptions enter the event stream.
#[derive(Serialize, Deserialize, Clone, Debug, Eq, PartialEq)]
pub struct DispatchObservation {
    pub issue: String,
    pub reason: Option<String>,
    pub state: String,
    pub blockers: Vec<String>,
    pub effective: DateTime<Utc>,
}

pub fn record_dispatch(
    config: &MemoryConfig,
    decisions: &[DispatchObservation],
    observed: DateTime<Utc>,
) -> Result<(), MemoryError> {
    if decisions.is_empty() || !config.enabled {
        return Ok(());
    }
    let db = open_index(config)?;
    db.write(|c| {
        for item in decisions {
            let key = normalize_issue_key(&item.issue);
            let payload = serde_json::to_string(item)?;
            let now = observed.to_rfc3339();
            let id = keyed_id(&["dispatch", &key, &now, &payload]);
            run_query(c,"MERGE (w:WorkItem {id:$key})
                MERGE (o:Observation {id:$id}) ON CREATE SET o.entity=$key,o.category='dispatch',o.observed=$now,o.payload=$payload
                MERGE (o)-[:EXPLAINS]->(w)",vec![("id",param(id)),("key",param(key)),("now",param(now)),("payload",param(payload))])?;
        }
        Ok(())
    })
}

/// Administrative reads only. Traverse concrete repository-qualified file
/// identities, preserving the snapshot in which a symbol was observed.
pub fn graph_investigation(
    config: &MemoryConfig,
    issue: Option<&str>,
    file: Option<(&str, &str)>,
    as_of: DateTime<Utc>,
) -> Result<SeedJson, MemoryError> {
    let Some(db) = open_existing_index_read_only(config)? else {
        return Ok(seed_json!({"items":[],"truncated":false}));
    };
    let keys = match (issue, file) {
        (Some(issue), None) if valid_dependency_key(issue) => vec![normalize_issue_key(issue)],
        (None, Some((repo, path))) if !repo.is_empty() && !path.is_empty() => {
            // Find candidate owners through the path, then select each
            // owner's latest revision at the cutoff, even if it is no
            // longer the active capture. A later removal must also win.
            let rows = db.read("MATCH (p:CodePath {id:$id})<-[:TOUCHED]-(v:Capture)<-[:HAS_CAPTURE]-(w:WorkItem)-[:HAS_CAPTURE]->(h:Capture)
                    WHERE p.repository=$repo AND v.owner=h.owner
                    RETURN DISTINCT w.id,h.owner,h.observed,h.active,h.id,v.id",
                vec![("id",param(keyed_id(&[repo,path]))),("repo",param(repo))])?;
            let mut latest = BTreeMap::new();
            for r in &rows {
                let seen = string_col(&r[2])?
                    .parse::<DateTime<Utc>>()
                    .map_err(graph_error)?;
                if seen > as_of {
                    continue;
                }
                let key = (string_col(&r[0])?, string_col(&r[1])?);
                let candidate = (
                    seen,
                    r[3] == Param::Bool(true),
                    string_col(&r[4])?,
                    r[4] == r[5],
                );
                let entry = latest.entry(key).or_insert(candidate);
                *entry = (*entry).max(candidate);
            }
            latest
                .into_iter()
                .filter(|(_, (_, _, _, matches))| *matches)
                .map(|((key, _), _)| key.to_owned())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .take(13)
                .collect()
        }
        _ => return Err(graph_error("provide one issue or repository file")),
    };
    let mut result = Vec::new();
    for key in keys.iter().take(12) {
        let mut events = graph_history(config, key, as_of)?;
        let history = events
            .as_array_mut()
            .ok_or_else(|| graph_error("missing history"))?;
        if history.is_empty() {
            continue;
        }
        let truncated = history.len() > 80;
        history.drain(..history.len().saturating_sub(80));
        history.reverse();
        result.push(seed_json!({"issue":key,"history":events,"truncated":truncated}));
    }
    Ok(seed_json!({"items":result,"truncated":keys.len()>12}))
}
