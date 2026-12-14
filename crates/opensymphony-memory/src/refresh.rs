// An offline refresh never reassigns the source. Keep the original capsule
// as the evidence of record and project subsequent observations beside it.
pub struct RefreshRequest<'a> {
    pub repository: Option<&'a str>,
    pub issues: &'a [String],
    pub include_archived: bool,
    pub after: Option<&'a str>,
    pub limit: Option<usize>,
    pub write: bool,
    pub recapture: bool,
    pub github: bool,
    pub tracker: Option<&'a dyn SeedTracker>,
    pub record_reviews: &'a [String],
}

struct RefreshRow {
    id: String,
    owner: String,
    repository: String,
    archived: bool,
    record: StoredCapture,
}

fn refresh_rows(
    config: &MemoryConfig,
    req: &RefreshRequest<'_>,
) -> Result<Vec<RefreshRow>, MemoryError> {
    let db =
        open_existing_index_read_only(config)?.ok_or_else(|| graph_error("no memory instance"))?;
    let mut wanted = req
        .issues
        .iter()
        .map(|k| normalize_issue_key(k))
        .collect::<BTreeSet<_>>();
    let mut seen = BTreeSet::new();
    let mut result = Vec::new();
    let rows = db.read(
        "MATCH (s:Source)-[:OWNS]->(v:Capture) WHERE v.active
         RETURN v.id,v.owner,s.repository,v.archived,v.payload ORDER BY v.workKey,v.owner",
        vec![],
    )?;
    for row in rows {
        let record: StoredCapture = serde_json::from_str(string_col(&row[4])?)?;
        let key = &record.issue.issue_key;
        let owner = string_col(&row[1])?;
        let stored_repository = string_col(&row[2])?;
        // A standalone live capture may predate binding to a repository.
        // Only the checkout verified against origin may supply its locator.
        let repository = if owner == LIVE_CAPTURE_OWNER && stored_repository.is_empty() {
            req.repository.unwrap_or_default()
        } else {
            stored_repository
        };
        let archived = row[3] == Param::Bool(true);
        if req.repository.is_some_and(|r| r != repository)
            || (!req.issues.is_empty() && !wanted.contains(key))
            || req.after.is_some_and(|a| key.as_str() <= a)
            || (archived && !req.include_archived)
        {
            continue;
        }
        if record.issue.concept_type != "issue-capsule" {
            continue;
        }
        if !seen.insert(key.clone()) {
            return Err(graph_error(format!(
                "multiple owners for {key}, select one repository"
            )));
        }
        if req.recapture
            && !(owner == format!("archive:{repository}")
                || owner == live_capture_owner(Some(repository))
                || owner == LIVE_CAPTURE_OWNER)
        {
            return Err(graph_error(format!(
                "refresh {key} in its registered source"
            )));
        }
        result.push(RefreshRow {
            id: string_col(&row[0])?.into(),
            owner: owner.into(),
            repository: repository.into(),
            archived,
            record,
        });
    }
    wanted.retain(|key| !seen.contains(key));
    if !wanted.is_empty() {
        return Err(graph_error(format!(
            "unknown, archived or out-of-scope capsule(s): {wanted:?}"
        )));
    }
    if req.repository.is_some()
        && result.is_empty()
        && req.after.is_none()
        && db
            .read(
                "MATCH (s:Source {repository:$repo}) RETURN s.id",
                vec![("repo", param(req.repository.unwrap_or_default()))],
            )?
            .is_empty()
    {
        return Err(graph_error("repository has no memory source"));
    }
    Ok(result)
}

// Atomic replacement avoids partial Markdown if the process exits. Check
// again immediately before promotion to catch edits made during planning.
fn replace_projection(path: &Path, before: Option<&str>, after: &str) -> Result<bool, MemoryError> {
    if path.is_symlink() || fs::read_to_string(path).ok().as_deref() != before {
        return Err(graph_error(format!(
            "{} changed during refresh",
            path.display()
        )));
    }
    if before == Some(after) {
        return Ok(false);
    }
    let parent = path
        .parent()
        .ok_or_else(|| graph_error("missing projection directory"))?;
    create_dir_all(parent)?;
    let err = |source| MemoryError::WriteFile {
        path: path.to_owned(),
        source,
    };
    let mut file = tempfile::NamedTempFile::new_in(parent).map_err(err)?;
    if before.is_some() {
        file.as_file()
            .set_permissions(fs::metadata(path).map_err(err)?.permissions())
            .map_err(err)?;
    }
    io::Write::write_all(&mut file, after.as_bytes()).map_err(err)?;
    file.as_file().sync_all().map_err(err)?;
    if before.is_some() {
        file.persist(path).map_err(|e| err(e.error))?;
    } else {
        file.persist_noclobber(path).map_err(|e| err(e.error))?;
    }
    Ok(true)
}

fn capsule_block(text: &str) -> Result<(&str, &str, &str), MemoryError> {
    let (start, body) = text
        .split_once(ISSUE_CAPSULE_BEGIN)
        .ok_or_else(|| graph_error("missing managed capsule start"))?;
    let (body, end) = body
        .split_once(ISSUE_CAPSULE_END)
        .ok_or_else(|| graph_error("missing managed capsule end"))?;
    if text.matches(ISSUE_CAPSULE_BEGIN).count() != 1
        || text.matches(ISSUE_CAPSULE_END).count() != 1
    {
        return Err(graph_error("ambiguous capsule boundaries"));
    }
    Ok((start, body, end))
}

fn sync_frontmatter(text: &str, key: &str, status: &str) -> Result<String, MemoryError> {
    let (yaml, rest) = text
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
        .ok_or_else(|| graph_error(format!("{key}: missing capsule frontmatter")))?;
    let header: serde_yaml::Value = serde_yaml::from_str(yaml).map_err(graph_error)?;
    if header["issue"].as_str() != Some(key) || header["type"].as_str() != Some("issue-capsule") {
        return Err(graph_error(format!("{key}: capsule identity mismatch")));
    }
    let old = header["docs_sync"]["status"]
        .as_str()
        .ok_or_else(|| graph_error(format!("{key}: missing sync state")))?;
    if old == status {
        return Ok(text.into());
    }
    let state = format!("\ndocs_sync:\n  status: {old}");
    if !yaml.contains(&state) {
        return Err(graph_error(format!("{key}: edited sync frontmatter")));
    }
    let updated = yaml.replacen(&state, &format!("\ndocs_sync:\n  status: {status}"), 1);
    Ok(format!("---\n{updated}\n---\n{rest}"))
}

const PROJECTION_MARK: &str = "\n<!-- OPENSYMPHONY EVIDENCE ";
fn render_evidence(record: &StoredCapture) -> String {
    let mut text = String::from("\n## Repository evidence\n\n");
    if !record.blocked_by.is_empty() {
        text.push_str(&format!("- Depends on {}\n", record.blocked_by.join(", ")));
    }
    let tests = record
        .issue
        .changed_files
        .iter()
        .filter_map(|p| p.to_str())
        .filter(|p| test_artifact(p))
        .collect::<BTreeSet<_>>();
    text.push_str(&format!(
        "- {} changed paths, including {} test paths\n",
        record.issue.changed_files.len(),
        tests.len()
    ));
    if record.prs.is_empty() && record.recovered.is_empty() {
        text.push_str("- No pull request linked to this capture.\n");
    }
    for excerpt in &record.recovered {
        let Some(number) = excerpt
            .locator
            .rsplit('/')
            .next()
            .and_then(|v| v.parse::<u64>().ok())
        else {
            continue;
        };
        text.push_str(&format!(
            "- [PR #{number}]({}) at `{}` ({})\n",
            excerpt.locator, excerpt.revision, excerpt.origin
        ));
        for path in excerpt.context.changed_tests.iter().take(3) {
            if !path.contains(['`', '\n', '\r', '<', '>']) {
                text.push_str(&format!("  - Test `{path}`\n"));
            }
        }
    }
    text
}

struct CapsuleEdit {
    path: PathBuf,
    before: Option<String>,
    after: String,
}

const REVIEW_HEADING: &str = "## Historical evidence review";
const REVIEW_MARK: &str = "<!-- OPENSYMPHONY RECAPTURE REVIEW v1 ";

// The note is human-authored and lives outside the managed projection. Neither
// its heading nor text copied into PR descriptions can authorize an exception.
fn historical_review(suffix: &str) -> Option<String> {
    let mut headings = suffix.lines().filter(|line| line.trim() == REVIEW_HEADING);
    headings.next()?;
    if headings.next().is_some() {
        return None;
    }
    let note = suffix
        .lines()
        .skip_while(|line| line.trim() != REVIEW_HEADING)
        .skip(1)
        .take_while(|line| !line.starts_with("## ") && !line.starts_with("# "))
        .filter(|line| !line.starts_with(REVIEW_MARK))
        .collect::<Vec<_>>()
        .join("\n");
    let note = note.trim();
    (!note.is_empty()).then(|| note.to_owned())
}

#[derive(Default)]
struct ReviewReport {
    gaps: BTreeMap<String, Vec<String>>,
    reviewed: BTreeMap<String, Vec<String>>,
    candidates: BTreeMap<String, BTreeMap<String, String>>,
}

impl ReviewReport {
    fn classify(
        &mut self,
        row: &RefreshRow,
        mut findings: EvidenceGaps,
        edit: &mut CapsuleEdit,
        requested: &mut BTreeSet<&str>,
    ) -> Result<(), MemoryError> {
        let key = &row.record.issue.issue_key;
        let (_, _, suffix) = capsule_block(&edit.after)?;
        let note = historical_review(suffix);
        let mut markers = String::new();
        for (finding, messages) in findings.reviewable {
            let Some(note) = &note else {
                findings.open.extend(messages);
                continue;
            };
            let token = keyed_id(&[
                "recapture-review-v1",
                &row.repository,
                &row.owner,
                key,
                &row.id,
                &finding,
                note,
            ]);
            let marker = format!("{REVIEW_MARK}{token} -->");
            let approved = suffix.lines().any(|line| line == marker);
            let record = requested.remove(token.as_str());
            if record && !approved {
                markers.push_str(&format!("{marker}\n"));
            }
            if approved || record {
                self.reviewed
                    .entry(key.clone())
                    .or_default()
                    .extend(messages);
            } else {
                self.candidates
                    .entry(key.clone())
                    .or_default()
                    .insert(finding, token);
                findings.open.extend(messages);
            }
        }
        if !markers.is_empty() {
            if !edit.after.ends_with('\n') {
                edit.after.push('\n');
            }
            edit.after.push_str(&markers);
        }
        if !findings.open.is_empty() {
            self.gaps.insert(key.clone(), findings.open);
        }
        Ok(())
    }
}
fn project_capsule(
    config: &MemoryConfig,
    record: &StoredCapture,
) -> Result<CapsuleEdit, MemoryError> {
    let issue = &record.issue;
    let key = &issue.issue_key;
    let path = config.issue_capsule_path(key);
    ensure_repo_contained(&config.repo_root, &path)?;
    if path.is_symlink() {
        return Err(graph_error(format!("{key}: symlink capsule")));
    }
    let before = path
        .try_exists()
        .map_err(graph_error)?
        .then(|| read_to_string(&path))
        .transpose()?;
    let source = before.as_deref().unwrap_or(&issue.body);
    let (prefix, current, suffix) = capsule_block(source)?;
    let (_, original, _) = capsule_block(&issue.body)?;
    let current_body = if let Some((prior, tail)) = current.split_once(PROJECTION_MARK) {
        let (hash, section) = tail
            .split_once(" -->\n")
            .ok_or_else(|| graph_error("invalid evidence marker"))?;
        if sha256_hex(section) != hash {
            return Err(graph_error(format!("{key}: edited evidence block")));
        }
        prior
    } else {
        current
    };
    if current_body != original {
        return Err(graph_error(format!(
            "{key}: edited managed capsule, reconcile before regeneration"
        )));
    }
    let evidence = render_evidence(record);
    let content = format!(
        "{prefix}{ISSUE_CAPSULE_BEGIN}{original}{PROJECTION_MARK}{} -->\n{evidence}{ISSUE_CAPSULE_END}{suffix}",
        sha256_hex(&evidence)
    );
    let after = sync_frontmatter(&content, key, &issue.docs_sync_status)?;
    Ok(CapsuleEdit {
        path,
        before,
        after,
    })
}

// The provider can recover a PR that was absent from the old export.
// Preserve existing PR details and add the verified locator to both the
// graph citation and the scoped source references for the new revision.
fn attach_recovered_prs(
    record: &mut StoredCapture,
    repository: &str,
    excerpts: &[SourceExcerpt],
) -> Result<bool, MemoryError> {
    let mut changed = false;
    for excerpt in excerpts.iter().filter(|e| e.origin.starts_with("github")) {
        let number = excerpt
            .locator
            .rsplit('/')
            .next()
            .and_then(|v| v.parse::<u64>().ok())
            .ok_or_else(|| graph_error("invalid PR locator"))?;
        if number == 0
            || !matches!(excerpt.revision.len(), 40 | 64)
            || !excerpt.revision.bytes().all(|b| b.is_ascii_hexdigit())
            || !excerpt.locator.eq_ignore_ascii_case(&format!(
                "https://github.com/{}/pull/{number}",
                github_slug(repository)?
            ))
        {
            return Err(graph_error("invalid recovered PR identity"));
        }
        if let Some(pr) = record.prs.iter_mut().find(|pr| pr.number == number) {
            if pr
                .merge_sha
                .as_ref()
                .is_some_and(|sha| sha != &excerpt.revision)
            {
                return Err(graph_error("conflicting merge identity"));
            }
            if pr.merge_sha.is_none() {
                pr.merge_sha = Some(excerpt.revision.clone());
                changed = true;
            }
            continue;
        }
        changed = true;
        let url = excerpt.locator.clone();
        record.prs.push(PullRequestEvidence {
            number,
            title: format!("PR #{number}"),
            url: Some(url.clone()),
            merge_sha: Some(excerpt.revision.clone()),
            ..Default::default()
        });
        let issue = &mut record.issue;
        issue.source_refs.push(MemorySourceRef {
            kind: "github_pr".into(),
            id: number.to_string(),
            url: Some(url.clone()),
            repo_id: Some(repository.into()),
            symbol_key: None,
            registration_source_id: None,
        });
        issue.citations.push(OkfCitation {
            id: format!("{}:pr:{number}", issue.issue_key),
            target: url,
            label: Some(format!("PR #{number}")),
        });
    }
    Ok(changed)
}

fn revise_capture(db: &GraphHandle, row: &RefreshRow) -> Result<(), MemoryError> {
    let issue = &row.record.issue;
    let new_id = keyed_id(&[&row.owner, &issue.concept_id, &issue.source_hash]);
    db.write(|c| {
        let active = run_query(
            c,
            "MATCH (v:Capture {id:$id}) WHERE v.active RETURN v.archived",
            vec![("id", param(&row.id))],
        )?;
        if active.len() != 1 || active[0][0] != Param::Bool(row.archived) {
            return Err(graph_error("capture changed during refresh"));
        }
        row.record.insert(c, &row.owner, &row.repository)?;
        run_query(
            c,
            "MATCH (v:Capture {id:$id}) SET v.archived=$archived",
            vec![
                ("id", param(&new_id)),
                ("archived", Param::Bool(row.archived)),
            ],
        )?;
        Ok(())
    })
}

pub async fn refresh_capsules(
    config: &MemoryConfig,
    req: RefreshRequest<'_>,
) -> Result<serde_json::Value, MemoryError> {
    if config.containment_root.is_some() || !config.repository_sources.is_empty() {
        return Err(graph_error("refresh capsules in the owning local checkout"));
    }
    if req.recapture && req.repository.is_none() {
        return Err(graph_error("specify --repository for recapture"));
    }
    if let Some(repository) = req.repository {
        check_refresh_remote(config, repository)?;
    }
    if req.limit.is_some_and(|n| !(1..=1000).contains(&n)) {
        return Err(graph_error("batch must be between 1 and 1000"));
    }
    let mut rows = refresh_rows(config, &req)?;
    let more = req.limit.is_some_and(|limit| rows.len() > limit);
    if let Some(limit) = req.limit {
        rows.truncate(limit)
    }
    let next = more
        .then(|| rows.last().map(|r| r.record.issue.issue_key.clone()))
        .flatten();
    let mut report = ReviewReport::default();
    let mut requested: BTreeSet<_> = req.record_reviews.iter().map(String::as_str).collect();
    if !requested.is_empty() && (!req.recapture || req.issues.is_empty()) {
        return Err(graph_error(
            "record reviews only with an explicit issue selection",
        ));
    }
    let mut revisions = Vec::new();
    let mut changes = BTreeMap::new();
    let mut edits = Vec::new();
    // Reject ambiguity before writing any files, including when a second
    // source has the same key but wasn't selected by --repository.
    let db = open_existing_index_read_only(config)?.ok_or_else(|| graph_error("missing graph"))?;
    let mut shared = BTreeSet::new();
    let mut keys = BTreeSet::new();
    for row in db.read("MATCH (v:Capture) WHERE v.active RETURN v.workKey", vec![])? {
        let key = string_col(&row[0])?.to_owned();
        if !keys.insert(key.clone()) {
            shared.insert(key);
        }
    }
    for row in &mut rows {
        let key = row.record.issue.issue_key.clone();
        if shared.contains(&key) {
            return Err(graph_error(format!(
                "{key}: shared capsule has multiple owners"
            )));
        }
        let mut changed = false;
        let mut findings = EvidenceGaps::default();
        if req.recapture {
            let tracker = if key.starts_with("PR-") {
                None
            } else {
                req.tracker
            };
            let (found, missing) =
                recover_evidence(config, &row.repository, &row.record, req.github, tracker).await?;
            findings = missing;
            let mut evidence = row
                .record
                .recovered
                .iter()
                .map(|e| (e.locator.clone(), e.clone()))
                .collect::<BTreeMap<_, _>>();
            for e in found {
                // Unmerged or unverifiable references never replace a
                // verified observation. Keep stronger remote context if
                // a later invocation is local-only.
                if e.revision.is_empty() || e.origin == "archive" {
                    continue;
                }
                if let Some(prior) = evidence.get(&e.locator) {
                    if prior.revision != e.revision {
                        return Err(graph_error(format!("{key}: conflicting merge identities")));
                    }
                    if prior.origin.starts_with("github") && !e.origin.starts_with("github") {
                        continue;
                    }
                }
                evidence.insert(e.locator.clone(), e);
            }
            let updated = evidence.into_values().collect::<Vec<_>>();
            let new_citations = attach_recovered_prs(&mut row.record, &row.repository, &updated)?;
            if new_citations || row.record.recovered != updated {
                let protected = db.read(
                    "MATCH (r:ClaimRevision {owner:$id}) WHERE r.state='accepted' OR r.state='disputed' RETURN r.id LIMIT 1",
                    vec![("id", param(&row.id))],
                )?;
                if !protected.is_empty() {
                    return Err(graph_error(format!(
                        "{key}: review active guidance before changing its source"
                    )));
                }
                let issue = &mut row.record.issue;
                issue.source_hash = keyed_id(&[
                    &issue.source_hash,
                    "recapture",
                    &serde_json::to_string(&updated)?,
                ]);
                issue.captured_at = Utc::now().to_rfc3339();
                issue.docs_sync_status = "pending".into();
                row.record.recovered = updated;
                revisions.push(key.clone());
                changed = true;
            }
        }
        let mut edit = project_capsule(config, &row.record)?;
        if changed || findings.reviewable.is_empty() {
            // A decision about the old capture cannot authorize the new one.
            let raw = findings.into_raw();
            if !raw.is_empty() {
                report.gaps.insert(key.clone(), raw);
            }
        } else if req.recapture {
            report.classify(row, findings, &mut edit, &mut requested)?;
        }
        if edit.before.as_ref() != Some(&edit.after) {
            changes.insert(
                key,
                render_diff_stat(
                    edit.before.as_deref().unwrap_or(""),
                    &edit.after,
                    &PathBuf::from(display_path(&config.repo_root, &edit.path)),
                ),
            );
        }
        edits.push((changed, edit));
    }
    drop(db);
    if !requested.is_empty() || (!req.record_reviews.is_empty() && !revisions.is_empty()) {
        return Err(graph_error(
            "stale or unknown review token or pending evidence revision; recapture first, then preview the selected issues again",
        ));
    }
    if req.write && (!changes.is_empty() || !revisions.is_empty()) {
        let writer = (!revisions.is_empty())
            .then(|| open_index(config))
            .transpose()?;
        for (row, (changed, edit)) in rows.iter().zip(edits) {
            if changed && let Some(db) = &writer {
                revise_capture(db, row)?;
            }
            // If interrupted after commit, repeating the operation repairs
            // the projection without creating another observation.
            replace_projection(&edit.path, edit.before.as_deref(), &edit.after)?;
        }
        if config.markdown_indexes && req.record_reviews.is_empty() {
            write_markdown_indexes(config)?;
        }
    }
    let mut result = serde_json::json!({
        "dry_run": !req.write,
        "selected": rows.len(),
        "archived": rows.iter().filter(|r| r.archived).count(),
        "next_after": next,
        "revisions": revisions,
        "changes": changes,
        "gaps": report.gaps,
    });
    if req.recapture {
        result["reviewed_exceptions"] = serde_json::to_value(report.reviewed)?;
        result["review_candidates"] = serde_json::to_value(report.candidates)?;
    }
    Ok(result)
}

pub fn refresh_repository(config: &MemoryConfig) -> Result<String, MemoryError> {
    let origin = Command::new(git_program())
        .args(["config", "--get", "remote.origin.url"])
        .current_dir(&config.repo_root)
        .output()
        .map_err(graph_error)?;
    if !origin.status.success() {
        return Err(graph_error("missing GitHub origin"));
    }
    let slug = github_locator(std::str::from_utf8(&origin.stdout).map_err(graph_error)?)?;
    Ok(format!("github:{slug}"))
}

pub fn check_refresh_remote(config: &MemoryConfig, repository: &str) -> Result<(), MemoryError> {
    let slug = seed_slug(config, repository)?;
    if !refresh_repository(config)?.eq_ignore_ascii_case(&format!("github:{slug}")) {
        return Err(graph_error(
            "checkout origin does not match the requested repository",
        ));
    }
    Ok(())
}
