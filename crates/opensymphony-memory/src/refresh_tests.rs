fn refresh_request<'a>(repo: Option<&'a str>, write: bool) -> RefreshRequest<'a> {
    RefreshRequest {
        repository: repo,
        issues: &[],
        include_archived: true,
        after: None,
        limit: None,
        write,
        recapture: repo.is_some(),
        github: false,
        tracker: None,
    }
}

#[test]
fn refresh_default_file_budget_and_explicit_overrides() -> Result<(), Box<dyn std::error::Error>> {
    let tmp = TempDir::new()?;
    let load = || {
        MemoryConfig::load(tmp.path(), None)
            .expect("load memory config")
            .code_intel
            .ast
            .max_files_per_request
    };
    assert_eq!(load(), 2000);
    let plan = plan_memory_init(tmp.path(), None, false)?;
    write_memory_init_plan(&plan)?;
    assert_eq!(load(), 2000);
    fs::write(
        plan.config_path,
        "code_intel:\n  ast:\n    max_files_per_request: 200\n",
    )?;
    assert_eq!(load(), 200);
    Ok(())
}

#[tokio::test]
async fn refresh_regenerates_missing_capsules_preserving_notes_and_detects_edits()
-> Result<(), Box<dyn std::error::Error>> {
    let tmp = TempDir::new()?;
    let config = config_for(tmp.path());
    let plan = plan_capture(
        &config,
        &sample_source(),
        &IssueSelection::default(),
        true,
        false,
    )?;
    write_capture_plan(&config, &plan, false)?;
    let path = config.issue_capsule_path("COE-123");
    let original = fs::read_to_string(&path)?;
    fs::remove_file(&path)?;
    let report = refresh_capsules(&config, refresh_request(None, false)).await?;
    assert!(report["changes"].get("COE-123").is_some());
    assert!(!path.exists());
    refresh_capsules(&config, refresh_request(None, true)).await?;
    assert!(fs::read_to_string(&path)?.contains("## Repository evidence"));
    fs::write(&path, format!("{original}\nManual note\n"))?;
    refresh_capsules(&config, refresh_request(None, true)).await?;
    let text = fs::read_to_string(&path)?;
    assert!(text.ends_with("\nManual note\n"));
    let report = refresh_capsules(&config, refresh_request(None, true)).await?;
    assert_eq!(report["changes"], serde_json::json!({}));
    for changed in [
        text.replace("## Repository evidence", "## Edits"),
        text.replace("## Original intent", "## My changes"),
        text.replace(ISSUE_CAPSULE_END, ""),
    ] {
        fs::write(&path, &changed)?;
        assert!(
            refresh_capsules(&config, refresh_request(None, true))
                .await
                .is_err()
        );
        assert_eq!(fs::read_to_string(&path)?, changed);
    }
    Ok(())
}

#[tokio::test]
async fn refresh_versioned_archived_owner_survives_recapture_and_replay()
-> Result<(), Box<dyn std::error::Error>> {
    let tmp = TempDir::new()?;
    let config = config_for(tmp.path());
    let git = |args: &[&str]| {
        let out = Command::new("git")
            .args(args)
            .current_dir(tmp.path())
            .output()
            .expect("start git");
        assert!(
            out.status.success(),
            "{:?}",
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8(out.stdout)
            .expect("git output")
            .trim()
            .to_string()
    };
    git(&["init", "-q"]);
    git(&[
        "remote",
        "add",
        "origin",
        "https://github.com/example/repo.git",
    ]);
    git(&[
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.org",
        "-c",
        "commit.gpgsign=false",
        "commit",
        "--allow-empty",
        "-m",
        "Retain the original replay cursor",
    ]);
    let mut source = sample_source();
    source.prs[0].merge_sha = Some(git(&["rev-parse", "HEAD"]));
    let plan = plan_capture(&config, &source, &IssueSelection::default(), true, false)?;
    write_capture_plan(&config, &plan, false)?;
    let mut stored = load_captures(&config, None)?.pop().expect("stored capture");
    let repo = "github:example/repo";
    let owner = format!("archive:{repo}");
    stored.issue.source_scope_refs =
        BTreeMap::from([(owner.clone(), stored.issue.scope_refs.clone())]);
    open_index(&config)?.write(|c| {
        statement(c, "MATCH (v:Capture) DETACH DELETE v")?;
        stored.insert(c, &owner, repo)?;
        statement(c, "MATCH (v:Capture) SET v.archived=true")
    })?;
    let mut changed = plan.clone();
    changed.selected[0].issue.title = "Foreign payload".into();
    assert!(write_capture_plan(&config, &changed, true).is_err());
    let req = || refresh_request(Some(repo), true);
    let mut excluded = req();
    excluded.include_archived = false;
    assert_eq!(refresh_capsules(&config, excluded).await?["selected"], 0);
    assert!(
        refresh_capsules(&config, refresh_request(Some("github:wrong/repo"), true))
            .await
            .is_err()
    );
    let dry = refresh_capsules(&config, refresh_request(Some(repo), false)).await?;
    assert_eq!(dry["revisions"], serde_json::json!(["COE-123"]));
    let applied = refresh_capsules(&config, req()).await?;
    assert_eq!(dry["revisions"], applied["revisions"]);
    assert_eq!(
        refresh_capsules(&config, req()).await?["revisions"],
        serde_json::json!([])
    );
    let db = open_existing_index_read_only(&config)?.expect("existing graph");
    let rows = db.read(
        "MATCH (v:Capture) RETURN v.owner,v.archived,v.active",
        vec![],
    )?;
    assert_eq!(rows.len(), 2);
    assert!(
        rows.iter()
            .all(|r| r[0] == param(&owner) && r[1] == Param::Bool(true))
    );
    assert_eq!(rows.iter().filter(|r| r[2] == Param::Bool(true)).count(), 1);
    assert!(fs::read_to_string(config.issue_capsule_path("COE-123"))?.contains("archive+git"));
    Ok(())
}

#[test]
fn refresh_public_topic_sync_is_scoped_safe_and_repeatable()
-> Result<(), Box<dyn std::error::Error>> {
    let tmp = TempDir::new()?;
    let config = config_for(tmp.path());
    let mut source = sample_source();
    source.prs[0].merge_sha = Some("f".repeat(40));
    source.prs[0].changed_files[0].path = "lib.rs".into();
    source.issues[0].title = "PRIVATE issue title".into();
    let plan = plan_capture(&config, &source, &IssueSelection::default(), true, false)?;
    write_capture_plan(&config, &plan, false)?;
    fs::write(tmp.path().join("lib.rs"), "")?;
    fs::create_dir_all(&config.docs.public_root)?;
    let guide = config.docs.public_root.join("memory-topics.yaml");
    let body = "repository: example/repo\ntopics:\n  openhands-runtime:\n    source: lib.rs\n    decision: Retain the last event ID.\n    check: Simulate disconnection.\n    caution: A replay can contain duplicates.\n";
    fs::write(&guide, body)?;
    let file = config.docs.public_root.join("openhands-runtime.md");
    fs::write(&file, "# Manual introduction\n")?;
    let sync = || plan_docs_sync(&config, &IssueSelection::default(), true, false);
    let plan = sync()?;
    let page = &plan.targets[0].after;
    assert!(page.contains("Retain the last event ID."));
    assert!(page.contains("[PR #456]"));
    assert!(
        !page.contains("PRIVATE")
            && !page.contains("COE-123")
            && !page.contains("Private work item")
    );
    write_docs_sync_plan(&config, &plan)?;
    assert!(fs::read_to_string(&file)?.starts_with("# Manual introduction"));
    assert!(
        fs::read_to_string(config.issue_capsule_path("COE-123"))?
            .contains("docs_sync:\n  status: synced")
    );
    assert_eq!(load_indexed_issues(&config)?[0].docs_sync_status, "synced");
    assert!(write_docs_sync_plan(&config, &sync()?)?.is_empty());
    fs::write(&guide, body.replace("example/repo", "other/repo"))?;
    assert!(!sync()?.targets[0].after.contains("PR #456"));
    fs::write(&guide, body.replace("lib.rs", "../outside"))?;
    assert!(sync().is_err());
    fs::write(
        &guide,
        body.replace(
            "Simulate disconnection.",
            "See .opensymphony/memory/issues/COE-123.md",
        ),
    )?;
    assert!(sync().is_err());
    Ok(())
}

#[tokio::test]
async fn refresh_cursor_is_exclusive_and_a_partial_sync_keeps_other_topics_pending()
-> Result<(), Box<dyn std::error::Error>> {
    let tmp = TempDir::new()?;
    let mut config = config_for(tmp.path());
    let mut other = config
        .areas
        .get("openhands-runtime")
        .expect("fixture area")
        .clone();
    other.slug = "second".to_string();
    other.docs_target = config.docs.public_root.join("second.md");
    config.areas.insert("second".into(), other);
    let mut source = sample_source();
    let mut issue = source.issues[0].clone();
    issue.identifier = "PR-456".into();
    source.issues.push(issue);
    let mut capture = plan_capture(&config, &source, &IssueSelection::default(), true, false)?;
    for item in &mut capture.selected {
        item.areas = vec!["openhands-runtime".into(), "second".into()];
    }
    write_capture_plan(&config, &capture, false)?;
    let mut first = refresh_request(None, true);
    first.limit = Some(1);
    let page = refresh_capsules(&config, first).await?;
    assert_eq!(page["next_after"], "COE-123");
    let mut second = refresh_request(None, false);
    second.after = page["next_after"].as_str();
    let next = refresh_capsules(&config, second).await?;
    assert_eq!(next["selected"], 1);
    assert!(next["changes"].get("PR-456").is_some());
    let area = IssueSelection {
        area: Some("second".into()),
        ..Default::default()
    };
    write_docs_sync_plan(&config, &plan_docs_sync(&config, &area, true, false)?)?;
    let pending = IssueSelection {
        since_last_sync: true,
        ..Default::default()
    };
    let full = plan_docs_sync(&config, &pending, true, false)?;
    assert_eq!(full.selected_issue_keys.len(), 2);
    write_docs_sync_plan(&config, &full)?;
    assert!(
        plan_docs_sync(&config, &pending, false, false)?
            .targets
            .is_empty()
    );
    Ok(())
}

#[cfg(unix)]
#[tokio::test]
async fn refresh_refuses_capsule_symlinks_and_malformed_topic_boundaries()
-> Result<(), Box<dyn std::error::Error>> {
    let tmp = TempDir::new()?;
    let config = config_for(tmp.path());
    let plan = plan_capture(
        &config,
        &sample_source(),
        &IssueSelection::default(),
        true,
        false,
    )?;
    write_capture_plan(&config, &plan, false)?;
    let path = config.issue_capsule_path("COE-123");
    let outside = TempDir::new()?;
    let other = outside.path().join("notes.md");
    fs::write(&other, "manual")?;
    fs::remove_file(&path)?;
    std::os::unix::fs::symlink(&other, &path)?;
    assert!(
        refresh_capsules(&config, refresh_request(None, true))
            .await
            .is_err()
    );
    assert_eq!(fs::read_to_string(&other)?, "manual");
    fs::create_dir_all(&config.docs.public_root)?;
    fs::write(
        config.docs.public_root.join("openhands-runtime.md"),
        format!("{TOPIC_DOC_END}\n{TOPIC_DOC_BEGIN}\n"),
    )?;
    assert!(plan_docs_sync(&config, &IssueSelection::default(), true, false).is_err());
    Ok(())
}

#[test]
fn refresh_attachment_recovery_binds_the_verified_pr_once() -> Result<(), Box<dyn std::error::Error>>
{
    let mut record = archived_capture("APP-1");
    record.prs.clear();
    let verified = SourceExcerpt {
        context: ReviewContext::default(),
        locator: "https://github.com/team/app/pull/29".into(),
        origin: "github+git".into(),
        revision: "a".repeat(40),
        text: "Record recovered from an issue attachment".into(),
    };
    let repo = "github:team/app";
    assert!(attach_recovered_prs(
        &mut record,
        repo,
        std::slice::from_ref(&verified)
    )?);
    assert!(!attach_recovered_prs(
        &mut record,
        repo,
        std::slice::from_ref(&verified)
    )?);
    assert!(
        attach_recovered_prs(
            &mut record,
            "github:other/repo",
            std::slice::from_ref(&verified)
        )
        .is_err()
    );
    assert_eq!(record.prs.len(), 1);
    assert_eq!(record.prs[0].number, 29);
    assert_eq!(record.prs[0].merge_sha.as_ref(), Some(&verified.revision));
    assert!(
        record
            .issue
            .source_refs
            .iter()
            .any(|r| r.id == "29" && r.repo_id.as_deref() == Some(repo))
    );
    let other = SourceExcerpt {
        revision: "b".repeat(40),
        ..verified
    };
    assert!(attach_recovered_prs(&mut record, repo, &[other]).is_err());
    Ok(())
}
