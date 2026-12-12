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
            let rows = db.read("MATCH (v:Capture)-[:TOUCHED]->(p:CodePath {id:$id})
                    WHERE v.active AND p.repository=$repo RETURN DISTINCT v.workKey,v.observed ORDER BY v.workKey",
                vec![("id",param(keyed_id(&[repo,path]))),("repo",param(repo))])?;
            let mut eligible = BTreeSet::new();
            for r in rows {
                if string_col(&r[1])?
                    .parse::<DateTime<Utc>>()
                    .map_err(graph_error)?
                    <= as_of
                {
                    eligible.insert(string_col(&r[0])?.to_owned());
                }
                if eligible.len() > 12 {
                    break;
                }
            }
            eligible.into_iter().collect()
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
