impl MemoryConfig {
    pub fn with_repository_source(mut self, source: MemoryRepositorySource) -> Self {
        self.repository_sources
            .insert(source.repository_id.clone(), source);
        self
    }

    pub fn with_repository_remote_locator(
        mut self,
        repository_id: impl Into<String>,
        remote_locator: impl Into<String>,
    ) -> Self {
        self.repository_remote_locators
            .insert(repository_id.into(), remote_locator.into());
        self
    }

    pub fn with_default_repository_id(mut self, repository_id: impl Into<String>) -> Self {
        self.default_repository_id = Some(repository_id.into());
        self
    }

    pub fn with_default_project_set_id(mut self, project_set_id: impl Into<String>) -> Self {
        self.default_project_set_id = Some(project_set_id.into());
        self
    }

    pub fn with_project_scope_ids(
        mut self,
        project_scope_ids: impl IntoIterator<Item = String>,
    ) -> Self {
        self.project_scope_ids.extend(project_scope_ids);
        self
    }
}

pub fn register_memory_source(
    config: &MemoryConfig,
    source: &RegisteredMemorySource,
) -> Result<(), MemoryError> {
    validate_memory_source(source)?;
    open_index(config)?.write(|c| {
        run_query(
            c,
            "MERGE (s:Source {id:$id}) SET s.repository=$repo,s.registration=$data",
            vec![
                ("id", param(&source.source_id)),
                ("repo", param(&source.repository_id)),
                ("data", param(serde_json::to_string(source)?)),
            ],
        )?;
        Ok(())
    })
}
pub fn registered_memory_sources(
    config: &MemoryConfig,
) -> Result<Vec<RegisteredMemorySource>, MemoryError> {
    let Some(db) = open_existing_index_read_only(config)? else {
        return Ok(vec![]);
    };
    decode_rows(db.read(
        "MATCH (s:Source) WHERE s.registration IS NOT NULL RETURN s.registration ORDER BY s.id",
        vec![],
    )?)
}
pub fn reconcile_memory_sources(
    config: &MemoryConfig,
    source_ids: &BTreeSet<String>,
) -> Result<(), MemoryError> {
    let current = registered_memory_sources(config)?;
    for source in current
        .iter()
        .filter(|x| !source_ids.contains(&x.source_id))
    {
        let repo = &source.repository_id;
        if !current
            .iter()
            .any(|x| x.repository_id == *repo && source_ids.contains(&x.source_id))
        {
            withdraw_code_repository(config, repo)?;
            withdraw_memory_repository_records(config, repo)?;
        }
        withdraw_memory_source_records(config, &source.source_id, repo)?;
    }
    Ok(())
}
pub fn withdraw_memory_source_records(
    config: &MemoryConfig,
    source_id: &str,
    repository_id: &str,
) -> Result<(), MemoryError> {
    open_index(config)?.write(|c|{
 run_query(c,"MATCH (s:Source {id:$id})-[:OWNS]->(v:Capture) WHERE s.repository=$repo DETACH DELETE v",vec![("id",param(source_id)),("repo",param(repository_id))])?;
 run_query(c,"MATCH (s:Source {id:$id}) WHERE s.repository=$repo DETACH DELETE s",vec![("id",param(source_id)),("repo",param(repository_id))])?;
 Ok(())})
}
pub fn withdraw_memory_repository_records(
    config: &MemoryConfig,
    repository_id: &str,
) -> Result<(), MemoryError> {
    open_index(config)?.write(|c| {
        run_query(
            c,
            "MATCH (s:Source {repository:$repo})-[:OWNS]->(v:Capture) DETACH DELETE v",
            vec![("repo", param(repository_id))],
        )?;
        Ok(())
    })
}
pub fn persist_scope_refs(
    config: &MemoryConfig,
    concept_id: &str,
    scope_refs: &[KnowledgeScope],
) -> Result<(), MemoryError> {
    update_captures(config, |record| {
        if record.issue.concept_id != concept_id {
            return false;
        }
        record.issue.scope_refs = scope_refs.to_vec();
        true
    })
}

fn validate_memory_source(source: &RegisteredMemorySource) -> Result<(), MemoryError> {
    if !source.repository_id.contains(':') {
        return Err(MemoryError::InvalidInput(
            "memory source repository_id must be a canonical provider-qualified ID".to_string(),
        ));
    }
    if source.commit_sha.trim().is_empty() {
        return Err(MemoryError::InvalidInput(
            "memory source commit_sha must not be empty".to_string(),
        ));
    }
    if source.source_id.trim().is_empty() {
        return Err(MemoryError::InvalidInput(
            "memory source source_id must not be empty".to_string(),
        ));
    }
    Ok(())
}
