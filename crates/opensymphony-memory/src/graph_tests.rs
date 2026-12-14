const HANDOFF: &str = "### Engineering handoff\n#### Diagnostics\n- Applies when: parsing unsupported syntax\n- Finding: Preserve the parser diagnostic during fallback\n- Why: An empty symbol list hides errors\n- Next check: run the fallback test\n- Evidence: tests/parser.rs::fallback";

#[test]
fn handoff_fields_survive_capture_and_scoped_dependency_read() {
    let tmp = TempDir::new().expect("repo");
    let cfg = config_for(tmp.path());
    let mut source = sample_source();
    let issue = &mut source.issues[0];
    issue.comments = vec![CommentEvidence {
        body: format!(
            "## Agent Harness Workpad\n{}\n{HANDOFF}\n### Notes\nprivate-environment",
            "plan ".repeat(500)
        ),
        source: Some("linear:workpad".into()),
        ..Default::default()
    }];
    let pr = &mut source.prs[0];
    pr.merge_sha = Some("a".repeat(40));
    let public = HANDOFF.replace("Preserve the parser diagnostic", "Retain the failing path");
    let rejected = HANDOFF.replace("tests/parser.rs::fallback", "/Users/private/local-path");
    pr.body = Some(format!("{rejected}\n{public}\n{HANDOFF}"));
    let mut draft = pr.clone();
    draft.number += 100;
    draft.title = "COE-123 open PR".into();
    draft.merge_sha = None;
    draft.body = Some(HANDOFF.replace("Preserve", "Unmerged"));
    source.prs.push(draft);
    let plan = plan_capture(
        &cfg,
        &source,
        &IssueSelection {
            identifiers: vec!["COE-123".into()],
            ..Default::default()
        },
        true,
        false,
    )
    .expect("plan");
    write_capture_plan(&cfg, &plan, false).expect("capture");
    let rows = open_index(&cfg).expect("db").read(
        "MATCH (:Capture)-[:OFFERS]->(h:Handoff) RETURN h.situation,h.finding,h.rationale,h.nextCheck,h.citation", vec![]
    ).expect("handoffs");
    assert_eq!(rows.len(), 2);
    assert!(rows.contains(&vec![
        param("parsing unsupported syntax"),
        param("Preserve the parser diagnostic during fallback"),
        param("An empty symbol list hides errors"),
        param("run the fallback test"),
        param("tests/parser.rs::fallback")
    ]));
    let mut opts = MemoryContextOptions::for_issue("COE-124", 4);
    opts.explicit_includes.push("COE-123".into());
    let context =
        context_for_issue_with_options(&cfg, &SourceFile::default(), &opts).expect("context");
    assert!(context.contains("Retain the failing path") && context.contains("Preserve the parser"));
    for hidden in ["private-environment", "Unmerged", "local-path"] {
        assert!(!context.contains(hidden));
    }
    let public = MemoryScopeFilter {
        max_visibility: Some(MemoryVisibility::Public),
        ..Default::default()
    };
    let restricted =
        context_for_issue_with_options_and_scope(&cfg, &SourceFile::default(), &opts, &public)
            .expect("scoped");
    assert!(!restricted.contains("Retain the failing path"));
}

#[test]
fn handoff_examples_and_rejected_entries_cannot_become_prose() {
    let secret = HANDOFF.replace("tests/parser.rs::fallback", "github_pat_private");
    let raw = format!(
        "<!--\n{HANDOFF}\n-->\n````md\n```\n{HANDOFF}\n````\n{secret}\n## Other\npublic summary"
    );
    let HandoffSource {
        entries: notes,
        prose,
        ..
    } = split_handoff(&raw);
    assert!(notes.is_empty());
    assert_eq!(prose.trim(), "## Other\npublic summary");
    assert!(
        split_handoff(&HANDOFF.replace("Why:", "Finding:"))
            .entries
            .is_empty()
    );
    assert_eq!(split_handoff(HANDOFF).entries.len(), 1);
}

fn archived_capture(key: &str) -> StoredCapture {
    let mut issue = fixture_issue();
    issue.issue_key = key.into();
    issue.title = format!("Maintenance {key}");
    issue.concept_id = format!("issues/{key}");
    issue.capsule_path = format!("issues/{key}.md").into();
    issue.body = format!("# Maintenance {key}");
    issue.visibility = MemoryVisibility::Public;
    StoredCapture{recovered:vec![],issue,prs:vec![PullRequestEvidence{number:27,url:Some("https://github.com/team/app/pull/27".into()),
        body:Some("Warning: Preserve parser diagnostics during fallback\nDecision: Keep revision membership immutable".into()),..Default::default()}],blocked_by:vec![]}
}

#[tokio::test]
async fn graph_seed_works_without_linear_and_rejects_unreviewed_or_revoked_advice() {
    let tmp = TempDir::new().expect("create temporary repository");
    let config = config_for(tmp.path());
    let db = open_index(&config).expect("open graph for writing");
    let mut consumer = archived_capture("TEAM-2");
    consumer.blocked_by.push("TEAM-1".into());
    consumer.issue.body.push_str("\n## Engineering handoff\n#### Parser\n- Applies when: parsing Rust\n- Finding: Keep fallback diagnostics visible\n- Next check: run parser suite\n- Evidence: src/parser.rs");
    db.write(|c| {
        for item in [archived_capture("TEAM-1"), consumer] {
            item.insert(c, "archive", "github:team/app")?;
        }
        statement(c, "MATCH (v:Capture) SET v.archived=true")
    })
    .expect("graph fixture");
    assert_eq!(
        db.read(
            "MATCH (:Capture)-[:OFFERS]->(h:Handoff) RETURN h.finding",
            vec![]
        )
        .expect("read handoff"),
        vec![vec![param("Keep fallback diagnostics visible")]]
    );
    let req = |action| SeedRequest {
        action,
        job: None,
        repository: Some("github:team/app"),
        issues: &[],
        github: false,
        tracker: None,
        batch: 1,
        profile: None,
    };
    let preview = seed_memory(&config, req("preview"))
        .await
        .expect("graph fixture");
    assert_eq!(preview["archived"], 2);
    let job = seed_memory(&config, req("run"))
        .await
        .expect("graph fixture");
    assert_eq!(job["state"], "paused");
    assert_eq!(job["requests"], 0);
    assert!(seed_memory(&config, req("run")).await.is_err());
    let job = seed_memory(
        &config,
        SeedRequest {
            job: job["id"].as_str(),
            ..req("resume")
        },
    )
    .await
    .expect("graph fixture");
    assert_eq!(job["state"], "complete");
    let claims = review_guidance(&config, "list", Some("TEAM-1"), None).expect("graph fixture");
    assert_eq!(claims.as_array().expect("graph fixture").len(), 2);
    let revision = claims[0]["revision"].as_str();
    let observed = claims[0]["observed"]
        .as_str()
        .expect("observation")
        .parse::<DateTime<Utc>>()
        .expect("timestamp");
    let history = graph_history(
        &config,
        "TEAM-1",
        observed - chrono::Duration::microseconds(1),
    )
    .expect("history");
    assert!(!history.to_string().contains(revision.expect("revision")));
    assert!(
        !brief(&config, "TEAM-1")
            .expect("graph fixture")
            .contains("Reviewed guidance")
    );
    review_guidance(&config, "accept", revision, None).expect("graph fixture");
    assert!(
        brief(&config, "TEAM-1")
            .expect("graph fixture")
            .contains("Reviewed guidance")
    );
    let public = MemoryScopeFilter {
        max_visibility: Some(MemoryVisibility::Public),
        ..Default::default()
    };
    assert!(
        !brief_with_scope(&config, "TEAM-1", &public)
            .expect("graph fixture")
            .contains("Reviewed guidance")
    );
    let query = MemoryContextOptions::for_issue("TEAM-2", 5);
    let context = context_for_issue_with_options(&config, &SourceFile::default(), &query)
        .expect("graph fixture");
    assert!(context.contains("Reviewed guidance"));
    for access in [MemoryGraphAccess::Public, MemoryGraphAccess::AllAccessible] {
        let graph = memory_graph_snapshot(&config, DEFAULT_MEMORY_GRAPH_BUNDLE_ID, access)
            .expect("graph fixture");
        assert_eq!(
            graph.nodes.iter().any(|n| n.id.starts_with("claim:")),
            access == MemoryGraphAccess::AllAccessible
        );
    }
    assert!(review_guidance(&config, "accept", revision, None).is_err());
    review_guidance(&config, "retire", revision, None).expect("graph fixture");
    assert!(
        !brief(&config, "TEAM-1")
            .expect("graph fixture")
            .contains("Reviewed guidance")
    );
    review_guidance(&config, "accept", claims[1]["revision"].as_str(), None)
        .expect("graph fixture");
    withdraw_memory_source_records(&config, "archive", "github:team/app").expect("graph fixture");
    assert!(brief(&config, "TEAM-1").is_err());
    assert_eq!(
        review_guidance(&config, "list", None, None).expect("graph fixture"),
        seed_json!([])
    );
}

#[test]
fn graph_transaction_rollback_and_archive_integrity() {
    let tmp = TempDir::new().expect("create temporary repository");
    let config = config_for(tmp.path());
    let root = tmp.path().join("archive");
    fs::create_dir(&root).expect("graph fixture");
    let mut item = archived_capture("TEAM-1");
    for id in ["github:team/app", "github:team/app@run-27"] {
        item.issue.scope_refs.push(KnowledgeScope {
            kind: KnowledgeScopeKind::Repository,
            id: id.into(),
            label: None,
        });
    }
    item.issue
        .source_scope_refs
        .insert("archive".into(), item.issue.scope_refs.clone());
    for invalid in [
        "github:team/app-other@run-27",
        "github:team/app@",
        "github:team/other@run-27",
    ] {
        assert!(!repository_scope_for(invalid, "github:team/app"));
    }
    let records=seed_json!([{"owner":"archive","repository":"github:team/app","archived":true,"capture":item}]).to_string();
    let manifest = seed_json!({"version":1,"repository":"github:team/app","issues":1,"files":{"records.json":sha256_hex(&records)}});
    fs::write(root.join("manifest.json"), manifest.to_string()).expect("graph fixture");
    fs::write(root.join("records.json"), b"[]").expect("graph fixture");
    assert!(migrate_graph(&config, &root, "import").is_err());
    assert!(!config.index_path.exists());
    fs::write(root.join("records.json"), records).expect("graph fixture");
    for step in ["preflight", "import", "import", "verify", "activate"] {
        assert_eq!(
            migrate_graph(&config, &root, step).expect("graph fixture")["issues"],
            1
        );
    }
    assert!(migrate_graph(&config, &root, "activate").is_err());
    let restored = load_captures(&config, Some("TEAM-1")).expect("restored");
    assert_eq!(
        restored[0].issue.source_scope_refs["archive"][1].id,
        "github:team/app@run-27"
    );
    let db = open_index(&config).expect("open graph for writing");
    let failed: Result<(), MemoryError> = db.write(|c| {
        archived_capture("TEAM-2").insert(c, "archive", "github:team/app")?;
        Err(graph_error("injected failure"))
    });
    assert!(failed.is_err());
    drop(db);
    assert_eq!(
        load_indexed_issues(&config).expect("graph fixture").len(),
        1
    );
    assert!(brief(&config, "TEAM-1").is_ok());
}

#[test]
fn graph_claims_require_supported_quotes_and_bounded_extraction() {
    let excerpt = SourceExcerpt {
        context: ReviewContext::default(),
        locator: "https://github.com/team/app/pull/2".into(),
        revision: String::new(),
        origin: "fixture".into(),
        text: "Advice: Run the integration suite before release".into(),
    };
    let mut lesson = local_findings(&excerpt).pop().expect("graph fixture");
    lesson.why = Some("inferred motivation".to_string());
    assert!(validate_lesson(&lesson, &excerpt).is_err());
    lesson.why = None;
    lesson.quote = "Unsupported evidence".into();
    assert!(validate_lesson(&lesson, &excerpt).is_err());
    assert_eq!(clean_excerpt("password=sample\nclean"), "clean");
    assert!(github_slug("github:org/../app").is_err());
    let mut profile = ExtractionProfile {
        endpoint: "http://localhost:9800/v1/chat/completions".into(),
        key_env: "OPENSYMPHONY_SEED_KEY".into(),
        model: "test".into(),
        max_requests: 1,
        timeout_seconds: None,
        max_input_tokens: 2000,
        max_output_tokens: 500,
        input_micros_per_million: 1000000,
        output_micros_per_million: 2000000,
        budget_micros: 3000,
    };
    assert_eq!(profile.reserve().expect("graph fixture"), 3000);
    profile.endpoint = "http://example.com/".into();
    assert!(profile.reserve().is_err());
}

#[test]
fn graph_seed_joins_hard_wrapped_constraints_and_abstains_on_fragments() {
    let excerpt = SourceExcerpt {
        context: ReviewContext::default(),
        locator: "https://github.com/team/app/pull/1".into(),
        revision: String::new(),
        origin: "archive+git".into(),
        text: clean_excerpt(
            "Merge branch\n\nFailed reads must not advance cadence timestamps, or cooldown\nwould hide a missed update.\n\notherwise must not trigger\n",
        ),
    };
    let claims = local_findings(&excerpt);
    assert_eq!(claims.len(), 1);
    assert_eq!(
        claims[0].quote,
        "Failed reads must not advance cadence timestamps, or cooldown would hide a missed update."
    );
}

#[test]
fn graph_withdrawal_and_conflict_preserve_independent_owner_data() {
    let tmp = TempDir::new().expect("temp repo");
    let config = config_for(tmp.path());
    let db = open_index(&config).expect("open");
    for owner in ["github:team/one", "github:team/two"] {
        let mut cap = archived_capture("APP-22");
        cap.issue.scope_refs.push(KnowledgeScope {
            kind: KnowledgeScopeKind::Repository,
            id: owner.to_string(),
            label: None,
        });
        cap.issue
            .changed_files
            .push(PathBuf::from(if owner.ends_with("one") {
                "src/first.rs"
            } else {
                "src/second.rs"
            }));
        db.write(|c| cap.insert(c, owner, owner))
            .expect("register owner");
    }
    let allowed = MemoryScopeFilter {
        authorized_repositories: Some(BTreeSet::from(["github:team/one".into()])),
        ..Default::default()
    };
    assert_eq!(
        scoped_issues(&config, None, &allowed).expect("scope")[0].changed_files,
        vec![PathBuf::from("src/first.rs")]
    );
    let results =
        related_by_paths_with_scope(&config, &["src/first.rs".into()], 1, &allowed).expect("paths");
    assert_eq!(results[0].snippet, "Changed src/first.rs");
    let mut conflict = archived_capture("APP-22");
    conflict.issue.title = "Different meaning".into();
    assert!(
        db.write(|c| conflict.insert(c, "github:team/two", "github:team/two"))
            .is_err()
    );
    withdraw_memory_repository_records(&config, "github:team/one").expect("withdraw");
    assert!(
        scoped_issues(&config, None, &allowed)
            .expect("scope")
            .is_empty()
    );
    let remaining = load_indexed_issues(&config).expect("remaining");
    assert_eq!(
        remaining[0].changed_files,
        vec![PathBuf::from("src/second.rs")]
    );
    assert_eq!(remaining[0].title, "Maintenance APP-22");
}

#[test]
fn graph_reader_guards_and_generations_survive_rollback_and_reopen() {
    let tmp = TempDir::new().expect("temp repo");
    let config = config_for(tmp.path());
    let writer = open_index(&config).expect("open for writing");
    let reader = open_existing_index_read_only(&config)
        .expect("open reader")
        .expect("instance");
    assert!(reader.write(|_| Ok(())).is_err());
    let before = reader.view("repo", "").expect("uncached");
    assert!(Arc::ptr_eq(
        &before,
        &writer.view("repo", "").expect("shared")
    ));
    assert!(
        writer
            .write::<()>(|_| Err(graph_error("cancelled")))
            .is_err()
    );
    assert_eq!(memory_generation(&config).expect("generation"), 0);
    writer.write(|_| Ok(())).expect("commit");
    assert!(!Arc::ptr_eq(
        &before,
        &reader.view("repo", "").expect("fresh")
    ));
    drop(reader);
    drop(writer);
    assert_eq!(memory_generation(&config).expect("reopen"), 1);
}

#[test]
fn overview_reads_use_native_membership_and_replay_is_idempotent() {
    let root = TempDir::new().expect("repo");
    let config = config_for(root.path());
    let db = open_index(&config).expect("open");
    let doc = CodeIntelDocumentInput {
        path: "src/graph.rs".into(),
        language: "rust".into(),
        content_sha256: "v1".into(),
        parser_id: "rust".into(),
        parser_version: "one".into(),
        query_pack_version: "one".into(),
        byte_len: 0,
        line_count: 0,
        symbols: vec![],
        edges: vec![],
        diagnostics: vec![],
    };
    let batch = CodeIntelPersistBatch {
        repo_id: "repo".into(),
        commit_sha: Some("deadbeef".into()),
        worktree_dirty: false,
        documents: vec![doc],
    };
    for _ in 0..2 {
        persist_code_intel_documents(&config, batch.clone()).expect("snapshot");
    }
    let rows = db
        .read(
            "MATCH (:Snapshot)-[:ANALYZED]->(f:FileVersion) RETURN f.path",
            vec![],
        )
        .expect("query");
    assert_eq!(rows, vec![vec![param("src/graph.rs")]]);
    db.0.views.lock().expect("cache").clear();
    assert_eq!(
        code_graph_repos(&config, false).expect("repos").repos[0].document_count,
        1
    );
    let graph = code_graph_snapshot(
        &config,
        "repo",
        CodeGraphSnapshotOptions {
            mode: CodeGraphMode::Atlas,
            path: None,
            symbol_key: None,
            depth: 1,
            aggregate: None,
            include_stale: false,
        },
    )
    .expect("atlas");
    assert!(
        graph
            .nodes
            .iter()
            .any(|n| n.path_display.as_deref() == Some("src/graph.rs"))
    );
    assert!(db.0.views.lock().expect("cache").is_empty());
}

#[tokio::test]
async fn graph_seed_cancel_stops_before_provider_and_preserves_receipts() {
    let root = TempDir::new().expect("root");
    let cfg = config_for(root.path());
    let db = open_index(&cfg).expect("graph");
    db.write(|c| archived_capture("ISS-1").insert(c, "seed-test", "github:team/app"))
        .expect("capture");
    let (_sender, rx) = tokio::sync::watch::channel(SeedSignal::Cancel);
    let job = seed_controlled(
        &cfg,
        SeedRequest {
            action: "run",
            repository: Some("github:team/app"),
            github: true,
            tracker: None,
            profile: None,
            issues: &[],
            job: None,
            batch: 10,
        },
        Some(rx),
    )
    .await
    .expect("stop");
    assert_eq!(job["state"], "cancelled");
    assert_eq!(job["position"], 0);
    assert_eq!(job["requests"], 0);
    assert_eq!(seed_jobs(&cfg).expect("jobs")[0]["state"], "cancelled");
}

#[test]
fn graph_seed_does_not_turn_unresolved_review_or_test_names_into_decisions() {
    let view = seed_json!({"reviews":[{"state":"CHANGES_REQUESTED","body":"Decision: Remove the fallback."}],"statusCheckRollup":[{"name":"test","conclusion":"FAILURE"}],"files":[{"path":"src/graph.test.ts"}]});
    let excerpt = SourceExcerpt {
        context: ReviewContext::from_github(&view),
        text: "Refactor the graph".into(),
        locator: "PR 1".into(),
        revision: "abc".into(),
        origin: "github".into(),
    };
    assert!(local_findings(&excerpt).is_empty());
    assert!(excerpt.context.reviews[0].starts_with("CHANGES_REQUESTED"));
    assert!(excerpt.context.checks[0].contains("FAILURE"));
    assert_eq!(excerpt.context.changed_tests, ["src/graph.test.ts"]);
    let unsupported = Lesson {
        kind: "decision".into(),
        finding: "Remove the fallback".into(),
        applies_when: "Updating tests".into(),
        why: None,
        next_check: "Run the suite".into(),
        quote: "Remove the fallback.".into(),
    };
    assert!(validate_lesson(&unsupported, &excerpt).is_err());
}

#[test]
fn graph_claim_replacement_retains_history_and_withholds_expired_guidance() {
    let root = TempDir::new().expect("repo");
    let cfg = config_for(root.path());
    let db = open_index(&cfg).expect("graph");
    let mut source = archived_capture("ISS-4");
    source.issue.areas.push("openhands-runtime".into());
    let mut sibling = archived_capture("ISS-5");
    sibling.issue.areas.push("openhands-runtime".into());
    sibling.issue.title = "Sibling entry".into();
    db.write(|c| sibling.insert(c, "team", "github:team/app"))
        .expect("insert");
    db.write(|c| source.insert(c, "team", "github:team/app"))
        .expect("insert");
    let capture = keyed_id(&["team", &source.issue.concept_id, &source.issue.source_hash]);
    let make = |finding: &str| {
        let excerpt = SourceExcerpt {
            locator: "https://github.com/team/app/pull/27".into(),
            revision: "fixture".into(),
            text: finding.to_string(),
            origin: "fixture".into(),
            context: Default::default(),
        };
        let lesson = Lesson {
            kind: "decision".into(),
            applies_when: "changing the provider".into(),
            finding: finding.into(),
            why: None,
            next_check: "run provider tests".into(),
            quote: finding.into(),
        };
        db.write(|c| record_lesson(c, &capture, &excerpt, &lesson))
            .expect("record")
    };
    let a = make("Emit the diagnostic before fallback.");
    let b = make("Preserve the complete diagnostic in the fallback.");
    review_guidance(&cfg, "accept", Some(&a), None).expect("accept");
    review_guidance(&cfg, "useful", Some(&a), None).expect("feedback");
    review_guidance(&cfg, "outdated", Some(&a), None).expect("dispute");
    assert_eq!(
        review_guidance(&cfg, "list", Some(&a), None).expect("list")[0]["feedback"]
            .as_array()
            .expect("feedback")
            .len(),
        2
    );
    assert!(
        !brief(&cfg, "ISS-4")
            .expect("brief")
            .contains("Emit the diagnostic")
    );
    assert!(review_guidance(&cfg, "accept", Some(&b), None).is_err());
    review_guidance_until(
        &cfg,
        "accept",
        Some(&b),
        Some(&a),
        Some(Utc::now() + chrono::Duration::days(7)),
    )
    .expect("replace");
    assert!(
        brief(&cfg, "ISS-4")
            .expect("brief")
            .contains("complete diagnostic")
    );
    assert_eq!(
        review_guidance(&cfg, "list", Some(&a), None).expect("old")[0]["state"],
        "superseded"
    );
    let topic = |ids: Vec<String>| {
        let plan = plan_docs_sync(
            &cfg,
            &IssueSelection {
                identifiers: ids,
                ..Default::default()
            },
            false,
            false,
        )
        .expect("sync");
        plan.targets[0]
            .after
            .split_once(TOPIC_DOC_BEGIN)
            .expect("managed section")
            .1
            .to_owned()
    };
    let full = topic(vec![]);
    assert_eq!(full, topic(vec!["ISS-4".into()]));
    assert!(full.contains("Sibling entry"));
    assert!(!full.contains("complete diagnostic"));
    db.write(|c| {
        put_observation(
            c,
            &keyed_id(&[&b, "valid_until"]),
            "valid_until",
            &b,
            &(Utc::now() - chrono::Duration::days(1)),
        )
    })
    .expect("advance clock");
    assert!(
        !brief(&cfg, "ISS-4")
            .expect("brief")
            .contains("Reviewed guidance")
    );
    assert_eq!(
        review_guidance(&cfg, "list", Some(&b), None).expect("new")[0]["state"],
        "expired"
    );
    assert!(
        graph_history(&cfg, "ISS-4", Utc::now())
            .expect("history")
            .to_string()
            .contains("superseded")
    );
}

#[test]
fn graph_dependency_delta_is_scoped_and_bounded() {
    let render = |items: &str| {
        format!("# Memory Context: T-1\n\n## Dependency revisions\n\n{items}\n\nsecret findings")
    };
    let before = render("- T-2 unavailable\n- T-3 unavailable\n- PRIVATE-1 unavailable");
    let after = render(&format!("- T-2 {}\n- T-3 unavailable", "f".repeat(64)));
    let delta = dependency_delta(&before, &after);
    assert!(delta.contains("T-2 updated") && delta.contains("Discard"));
    for rejected in ["PRIVATE", "secret", "T-3"] {
        assert!(!delta.contains(rejected));
    }
    assert!(dependency_delta(&after, &after).is_empty());
    assert!(dependency_delta(&after, &before).contains("T-2 unavailable"));
    assert!(
        dependency_delta(
            "",
            &render(
                &(1..300)
                    .map(|i| format!("- T-{i} unavailable\n"))
                    .collect::<String>()
            )
        )
        .len()
            < 800
    );
}

#[test]
fn graph_dispatch_and_test_evidence_respect_observation_cutoff() {
    let tmp = TempDir::new().expect("temp");
    let cfg = config_for(tmp.path());
    let db = open_index(&cfg).expect("graph");
    let mut src = archived_capture("WORK-2");
    src.issue.changed_files.push("tests/parser.rs".into());
    db.write(|c| src.insert(c, "owner", "github:team/app"))
        .expect("write");
    let start = "2026-09-10T00:00:00Z"
        .parse::<DateTime<Utc>>()
        .expect("date");
    let d = DispatchObservation {
        issue: "WORK-2".into(),
        reason: Some("at_capacity".into()),
        state: "pending".into(),
        blockers: vec![],
        effective: start - chrono::Duration::hours(1),
    };
    for _ in 0..2 {
        record_dispatch(&cfg, std::slice::from_ref(&d), start).expect("dispatch");
    }
    let history = graph_history(&cfg, "WORK-2", start).expect("history");
    assert_eq!(
        history
            .as_array()
            .expect("array")
            .iter()
            .filter(|v| v["kind"] == "dispatch")
            .count(),
        1
    );
    let prior =
        graph_history(&cfg, "WORK-2", start - chrono::Duration::seconds(1)).expect("history");
    assert!(!prior.to_string().contains("at_capacity"));
    let related = |repo| {
        graph_investigation(&cfg, None, Some((repo, "tests/parser.rs")), start).expect("related")
    };
    assert!(related("github:team/app").to_string().contains("test_file"));
    assert_eq!(related("github:team/other")["items"], seed_json!([]));
}

// Fixed, synthetic PR-only corpus. Consumers, search questions and expected
// action fragments never enter the source. Each case owns a distinct chain.
#[test]
fn graph_private_transfer_corpus() {
    let constraints = [
        (
            "When the socket reconnects, reconcile the backlog because notifications can be lost.",
            "reconcile the backlog",
        ),
        (
            "When a runtime is detached, check its session before retrying to prevent duplicate turns.",
            "check its session",
        ),
        (
            "If the repository changes, invalidate cached paths because checkout identity matters.",
            "invalidate cached paths",
        ),
        (
            "When a capture is pending, retry the read before editing to avoid missing constraints.",
            "retry the read",
        ),
        (
            "If a file is oversized, report missing coverage because empty output can mislead.",
            "report missing coverage",
        ),
        (
            "When operator input arrives, preserve the event order to prevent stale approvals.",
            "preserve the event order",
        ),
        (
            "When retry capacity is full, defer dispatch because the scheduler owns capacity.",
            "defer dispatch",
        ),
        (
            "If parsing fails, retain fallback diagnostics because the AST may be incomplete.",
            "retain fallback diagnostics",
        ),
        (
            "When a run resumes, send only changes to avoid repeating the initial prompt.",
            "send only changes",
        ),
        (
            "When restoring a backup, verify its digest to prevent partial activation.",
            "verify its digest",
        ),
        (
            "If the root disappears, partition the remaining records so that orphans remain reachable.",
            "partition the remaining records",
        ),
        (
            "When the reviewer disputes advice, withhold the assertion to prevent misleading successors.",
            "withhold the assertion",
        ),
        (
            "When a source is revoked, drop its evidence because grants have changed.",
            "drop its evidence",
        ),
        (
            "If a provider times out, retain the reservation because billing is unknown.",
            "retain the reservation",
        ),
        (
            "When opening a symbol, qualify the repository to prevent sibling collisions.",
            "qualify the repository",
        ),
        (
            "If an import is interrupted, reopen its staging file to avoid overwriting live data.",
            "reopen its staging file",
        ),
        (
            "When changing profiles, discard late responses to prevent cross-project disclosure.",
            "discard late responses",
        ),
        (
            "When reviewing validation, inspect the exact revision because test names prove no outcome.",
            "inspect the exact revision",
        ),
        (
            "When a conversation starts, wait for readiness because an early event can be missed.",
            "wait for readiness",
        ),
        (
            "If an attachment is inaccessible, preserve the stored PR to avoid losing recovery evidence.",
            "preserve the stored PR",
        ),
    ];
    let architecture = [
        (
            "Use a single scheduler writer because two owners can race.",
            "scheduler writer",
            "two owners",
        ),
        (
            "Retain unknown payloads because wire schemas evolve.",
            "unknown payloads",
            "schemas evolve",
        ),
        (
            "Keep source grants local because worker credentials are scoped.",
            "source grants",
            "credentials",
        ),
        (
            "Separate issue capsules from guidance because suggestions need review.",
            "capsules guidance",
            "need review",
        ),
        (
            "Store immutable membership because snapshots share files.",
            "immutable membership",
            "share files",
        ),
        (
            "Preserve reference hints because unresolved calls lack a trustworthy target.",
            "reference hints",
            "unresolved calls",
        ),
        (
            "Cache views by generation because mutable results become stale.",
            "views generation",
            "mutable results",
        ),
        (
            "Prefer an HTML overlay when native painting fails because keyboard support must survive.",
            "overlay painting",
            "keyboard support",
        ),
        (
            "Treat observed timestamps separately because merge dates can predate discovery.",
            "observed timestamps",
            "predate discovery",
        ),
        (
            "Scope file versions by repository because identical paths can have different owners.",
            "file versions",
            "different owners",
        ),
    ];
    let tmp = TempDir::new().expect("root");
    let cfg = config_for(tmp.path());
    let db = open_index(&cfg).expect("store");
    let mut proposals = Vec::new();
    let started = std::time::Instant::now();
    for (i, text) in constraints
        .iter()
        .map(|c| c.0)
        .chain(architecture.iter().map(|c| c.0))
        .enumerate()
    {
        let item = archived_capture(&format!("CASE-{i}"));
        let mut consumer = archived_capture(&format!("NEXT-{i}"));
        consumer.blocked_by.push(item.issue.issue_key.clone());
        let capture = keyed_id(&["source", &item.issue.concept_id, &item.issue.source_hash]);
        let excerpt = SourceExcerpt {
            locator: format!("https://github.com/team/app/pull/{}", 1000 + i),
            revision: format!("{i:040x}"),
            origin: "fixture".into(),
            context: ReviewContext {
                changed_tests: vec![format!("tests/contract_{i}.rs")],
                ..Default::default()
            },
            text: format!("Maintenance\nFile list\n{text}\nNo check reported."),
        };
        let notes = local_findings(&excerpt);
        assert_eq!(notes.len(), 1, "case {i}");
        let id = db
            .write(|c| {
                item.insert(c, "source", "github:team/app")?;
                consumer.insert(c, "source", "github:team/app")?;
                record_lesson(c, &capture, &excerpt, &notes[0])
            })
            .expect("stage");
        proposals.push(id);
    }
    let context = |i| {
        context_for_issue(&cfg, &SourceFile::default(), &format!("NEXT-{i}"), 3).expect("context")
    };
    for (i, (_, expected)) in constraints.iter().enumerate() {
        assert!(!context(i).contains(expected), "unreviewed guidance leaked");
    }
    for id in proposals {
        review_guidance(&cfg, "accept", Some(&id), None).expect("fixture review");
    }
    for (i, (_, expected)) in constraints.iter().enumerate() {
        let result = context(i);
        let note = result
            .split_once("Reviewed guidance\n")
            .expect("reviewed")
            .1
            .lines()
            .next()
            .expect("first");
        assert!(
            note.contains(expected)
                && note.contains(&format!("contract_{i}.rs"))
                && note.len() < 800,
            "dependency {i}"
        );
        assert!(!note.contains("passed"));
    }
    for (i, (_, question, expected)) in architecture.iter().enumerate() {
        let hits = search(&cfg, question, 3).expect("search");
        let answer = brief(&cfg, &hits.first().expect("top").issue_key).expect("brief");
        assert!(
            answer.contains(expected) && answer.contains(&format!("pull/{}", 1020 + i)),
            "question {i}"
        );
    }
    assert!(
        search_with_scope(
            &cfg,
            "scheduler writer",
            3,
            &MemoryScopeFilter {
                max_visibility: Some(MemoryVisibility::Public),
                ..Default::default()
            }
        )
        .expect("public")
        .is_empty()
    );
    eprintln!(
        "Synthetic dependency 20/20, architecture 10/10, elapsed {:?}",
        started.elapsed()
    );
}

#[test]
fn repeated_capture_preserves_observed_history() {
    let tmp = TempDir::new().expect("temp");
    let cfg = config_for(tmp.path());
    let db = open_index(&cfg).expect("graph");
    let mut source = archived_capture("REPLAY-1");
    for date in ["2026-03-01T00:00:00Z", "2026-05-01T00:00:00Z"] {
        source.issue.captured_at = date.into();
        db.write(|c| source.insert(c, "team", "github:team/app"))
            .expect("insert");
    }
    let at = "2026-04-01T00:00:00Z".parse().expect("date");
    let events = graph_history(&cfg, "REPLAY-1", at).expect("history");
    assert_eq!(events[0]["observed"], "2026-03-01T00:00:00Z");
    assert_eq!(events[0]["kind"], "capture");
    assert_eq!(events.as_array().expect("history").len(), 2);
}

#[test]
fn historical_path_uses_latest_capture_at_cutoff() {
    let tmp = TempDir::new().expect("temp");
    let cfg = config_for(tmp.path());
    let db = open_index(&cfg).expect("db");
    let mut source = archived_capture("REC-1");
    for (month, path) in [(1, "src/old.rs"), (2, "src/old.rs"), (3, "src/new.rs")] {
        source.issue.captured_at = format!("2026-0{month}-01T00:00:00Z");
        source.issue.source_hash = month.to_string();
        source.issue.changed_files = vec![path.into()];
        db.write(|c| source.insert(c, "app", "github:team/app"))
            .expect("capture");
    }
    let matches = |month, path| {
        let at = format!("2026-0{month}-15T00:00:00Z").parse().expect("date");
        graph_investigation(&cfg,None,Some(("github:team/app",path)),at).expect("history")["items"].as_array().expect("items").len()
    };
    assert_eq!(matches(1, "src/old.rs"), 1);
    assert_eq!(matches(2, "src/old.rs"), 1);
    assert_eq!(matches(3, "src/old.rs"), 0);
    assert_eq!(matches(2, "src/new.rs"), 0);
    assert_eq!(matches(3, "src/new.rs"), 1);
}

#[test]
fn registered_local_capture_rebinds_its_scopes_and_provenance() {
    let local = TempDir::new().expect("local");
    let catalog = TempDir::new().expect("central");
    let src = config_for(local.path());
    let repo = "github:team/app";
    let owner = "github:team/app:legacy";
    let target = config_for(catalog.path())
        .with_default_project_set_id("group")
        .with_repository_source(MemoryRepositorySource {
            repository_id: repo.into(),
            root: local.path().into(),
            commit_sha: None,
            project_scope_ids: BTreeSet::from(["project".into()]),
            target_branch: None,
        });
    register_memory_source(
        &target,
        &RegisteredMemorySource {
            source_id: owner.into(),
            repository_id: repo.into(),
            commit_sha: "head".into(),
            kind: MemorySourceKind::LegacyStore,
            root: local.path().into(),
            status: MemorySourceRegistrationStatus::Registered,
            generation: "1".into(),
        },
    )
    .expect("register");
    let mut capture = archived_capture("APP-27");
    capture.issue.areas.push("runtime".into());
    capture.issue.source_refs.push(MemorySourceRef {
        kind: "path".into(),
        id: "src/lib.rs".into(),
        url: None,
        repo_id: None,
        symbol_key: None,
        registration_source_id: Some("local".into()),
    });
    open_index(&src)
        .expect("local")
        .write(|c| capture.insert(c, "local", ""))
        .expect("save");
    merge_legacy_memory_index(&target, &src, owner).expect("merge");
    let mut scope = MemoryScopeFilter {
        repo: Some(repo.into()),
        project: Some("project".into()),
        project_set: Some("group".into()),
        ..Default::default()
    };
    let items = scoped_issues(&target, None, &scope).expect("read");
    assert_eq!(items.len(), 1);
    assert_eq!(items[0].source_scope_refs[owner], items[0].scope_refs);
    assert_eq!(
        items[0].source_refs[0].registration_source_id.as_deref(),
        Some(owner)
    );
    assert!(items[0].area_source_ids["runtime"].contains(owner));
    scope.repo = Some("github:team/other".into());
    assert!(
        scoped_issues(&target, None, &scope)
            .expect("read")
            .is_empty()
    );
}

#[test]
fn parent_registration_rebinds_only_the_local_alias_and_rejects_unverified_evidence() {
    let mut issue = archived_capture("APP-42").issue;
    for repo in ["local", "github:team/lib"] {
        for id in [repo.to_owned(), format!("{repo}@run-42")] {
            issue.scope_refs.push(KnowledgeScope {
                kind: KnowledgeScopeKind::Repository,
                id,
                label: None,
            });
        }
        issue.source_refs.push(MemorySourceRef {
            kind: "parent_terminal_runtime_envelope".into(),
            id: format!(
                "run=run-42;attempt=1;repo={repo};target_commit={}",
                "a".repeat(40)
            ),
            repo_id: Some(repo.into()),
            registration_source_id: None,
            url: None,
            symbol_key: None,
        });
    }
    issue
        .source_scope_refs
        .insert("local".into(), issue.scope_refs.clone());
    let repo = "github:team/app";
    let owner = "github:team/app:legacy_store";
    let sibling = issue.source_refs[1].id.clone();
    rebind_repository_alias(&mut issue, "local", repo);
    let bind =
        |item: &mut IndexedIssue| bind_registered_scopes(item, repo, owner, &BTreeSet::new(), None);
    bind(&mut issue).expect("verified parent");
    assert_eq!(issue.source_scope_refs[owner], issue.scope_refs);
    assert!(issue.source_refs[0].id.contains(";repo=github:team/app;"));
    assert_eq!(issue.source_refs[1].id, sibling);
    assert!(
        issue
            .scope_refs
            .iter()
            .any(|s| s.id == "github:team/app@run-42")
    );

    let mut missing = issue.clone();
    missing.source_refs.pop();
    assert!(bind(&mut missing).is_err());
    let mut other_run = issue.clone();
    other_run.source_refs[1].id = sibling.replace("run-42", "run-99");
    assert!(bind(&mut other_run).is_err());
    let mut ordinary = issue.clone();
    ordinary.source_refs[1].kind = "github_pr".into();
    assert!(bind(&mut ordinary).is_err());
    issue
        .source_scope_refs
        .get_mut(owner)
        .expect("owner")
        .push(KnowledgeScope {
            kind: KnowledgeScopeKind::Repository,
            id: "github:team/unverified".into(),
            label: None,
        });
    assert!(bind(&mut issue).is_err());
}

#[test]
fn directory_diagnostics_are_scoped_and_limited_across_files() {
    let root = TempDir::new().expect("repo");
    let config = config_for(root.path());
    let db = open_index(&config).expect("open");
    let doc = |path: &str| CodeIntelDocumentInput {
        path: path.into(),
        language: "rust".into(),
        content_sha256: "v1".into(),
        parser_id: "rust".into(),
        parser_version: "one".into(),
        query_pack_version: "one".into(),
        byte_len: 0,
        line_count: 0,
        symbols: vec![],
        edges: vec![],
        diagnostics: vec![CodeIntelDiagnosticInput {
            kind: "warning".into(),
            severity: "warning".into(),
            message: path.into(),
            start_line: 1,
            start_col: 0,
            end_line: 1,
            end_col: 1,
            start_byte: 0,
            end_byte: 1,
        }],
    };
    let batch = CodeIntelPersistBatch {
        repo_id: "repo".into(),
        commit_sha: Some("deadbeef".into()),
        worktree_dirty: false,
        documents: vec![doc("src/a.rs"), doc("src/nested/b.rs"), doc("src2/c.rs")],
    };

    persist_code_intel_documents(&config, batch).expect("snapshot");
    let read = |path, limit| {
        query_context_diagnostics_for_path(&config, &db, "repo", "deadbeef", path, limit)
            .expect("diagnostics")
    };
    let (rows, more) = read("src", 2);
    assert_eq!(
        rows.iter().map(|r| r.path.as_str()).collect::<Vec<_>>(),
        ["src/a.rs", "src/nested/b.rs"]
    );
    assert!(!more);
    assert!(read("src", 1).1);
    assert_eq!(read("src/a.rs", 5).0.len(), 1);
    assert!(read("sr", 1).0.is_empty());
}

#[test]
fn revisiting_an_older_code_snapshot_only_moves_the_head() {
    let temp = TempDir::new().expect("repo");
    let cfg = config_for(temp.path());
    let db = open_index(&cfg).expect("graph");
    for (revision, day) in [("a", "01"), ("b", "02"), ("a", "03")] {
        CodeView {
            repo: "repo".into(),
            revision: revision.into(),
            observed: format!("2026-05-{day}T00:00:00Z"),
            ..Default::default()
        }
        .persist(&db)
        .expect("persist");
    }
    let head = db.view("repo", "").expect("head");
    assert_eq!(head.revision, "a");
    assert_eq!(head.observed, "2026-05-01T00:00:00Z");
    let second = db.view("repo", "b").expect("second");
    assert_eq!(second.observed, "2026-05-02T00:00:00Z");
    assert_eq!(
        db.read("MATCH (s:Snapshot) RETURN s.id", vec![])
            .expect("snapshots")
            .len(),
        2
    );
}

#[test]
fn local_rebuild_allows_a_changed_live_recapture() {
    for repo in [None, Some("github:team/app")] {
        let temp = TempDir::new().expect("temp");
        let mut cfg = config_for(temp.path());
        cfg.default_repository_id = repo.map(str::to_owned);
        let mut input = sample_source();
        let selection = IssueSelection {
            identifiers: vec!["COE-123".into()],
            ..Default::default()
        };
        let capture = |source: &SourceFile| {
            let plan = plan_capture(&cfg, source, &selection, true, false).expect("plan");
            write_capture_plan(&cfg, &plan, false).expect("write");
        };
        capture(&input);
        refresh_memory_index_from_okf(&cfg, &cfg.memory_root).expect("rebuild");
        let rebuilt = load_captures(&cfg, Some("COE-123")).expect("read");
        assert_eq!(rebuilt.len(), 1);
        assert!(
            rebuilt[0]
                .issue
                .source_scope_refs
                .contains_key(&live_capture_owner(repo))
        );
        input
            .issues
            .iter_mut()
            .find(|i| i.identifier == "COE-123")
            .expect("task")
            .title = "Revised handling of disconnects".into();
        capture(&input);
        let current = load_captures(&cfg, Some("COE-123")).expect("load");
        assert_eq!(current.len(), 1);
        assert!(current[0].issue.title.contains("Revised handling"));
    }
}

#[test]
fn migration_distinguishes_parent_provenance_from_ownership() {
    let tmp = TempDir::new().expect("repo");
    let cfg = config_for(tmp.path());
    let archive = tmp.path().join("archive");
    fs::create_dir(&archive).expect("dir");
    let mut source = sample_source();
    let parent = source
        .issues
        .iter_mut()
        .find(|i| i.identifier == "COE-123")
        .expect("issue");
    parent.parent_integration = true;
    parent.execution_run_id = Some("parent-42".into());
    parent.verified_repository_commits = BTreeMap::from([
        ("github:team/app".into(), "a".repeat(40)),
        ("github:team/lib".into(), "b".repeat(40)),
    ]);
    let plan = plan_capture(
        &cfg,
        &source,
        &IssueSelection {
            identifiers: vec!["COE-123".into()],
            ..Default::default()
        },
        true,
        false,
    )
    .expect("plan");
    write_capture_plan(&cfg, &plan, false).expect("write");
    let mut capture = load_captures(&cfg, Some("COE-123"))
        .expect("source")
        .pop()
        .expect("capture");
    // Match the extractor's bundle-relative path contract.
    capture.issue.capsule_path = capture
        .issue
        .capsule_path
        .strip_prefix(&cfg.memory_root)
        .expect("local capsule")
        .to_owned();
    assert!(valid_capture_provenance(&capture.issue, "github:team/app"));
    let owner = live_capture_owner(None);
    let repo = "github:team/app";
    let dest = TempDir::new().expect("destination");
    let target = config_for(dest.path());
    let prepare = |data: &StoredCapture| {
        let raw = seed_json!([{"owner":owner,"repository":repo,"archived":true,"capture":data}])
            .to_string();
        let manifest = seed_json!({"version":1,"issues":1,"repository":repo,"files":{"records.json":sha256_hex(&raw)}});
        fs::write(archive.join("records.json"), raw).expect("write");
        fs::write(archive.join("manifest.json"), manifest.to_string()).expect("write");
    };
    prepare(&capture);
    for action in ["preflight", "import", "verify", "activate"] {
        migrate_graph(&target, &archive, action).expect("verified parent");
    }
    let rows = load_captures(&target, None).expect("rows");
    assert_eq!(rows[0].issue.source_refs, capture.issue.source_refs);
    let parent_ref = capture
        .issue
        .source_refs
        .iter_mut()
        .find(|r| r.repo_id.as_deref() == Some("github:team/lib"))
        .expect("parent ref");
    parent_ref.id = parent_ref.id.replace("parent-42", "parent-99");
    prepare(&capture);
    assert!(migration_sources(&archive).is_err());
    capture
        .issue
        .source_refs
        .retain(|r| r.repo_id.as_deref() != Some("github:team/lib"));
    prepare(&capture);
    assert!(migration_sources(&archive).is_err());
}

#[test]
fn migration_accepts_code_history_before_first_capture() {
    for version in [1, 2] {
        let temp = TempDir::new().expect("temp");
        let cfg = config_for(temp.path());
        let archive = temp.path().join("archive");
        fs::create_dir(&archive).expect("mkdir");
        let repo = "github:team/code";
        let files = seed_json!([{"path":"src/lib.rs","metadata":{"language":"rust","content_sha256":"v1","parser_version":"1","query_pack_version":"1","analyzed":false,"skip_reason":"limit"},"document":null}]);
        let snapshot=seed_json!([{"repository":repo,"revision":"abc123","branch":"main","fingerprint":"f","observed":"2026-01-01T00:00:00Z","missing":0,"files":files}]).to_string();
        let write = |snapshots: &str| {
            let mut manifest = seed_json!({"version":version,"repository":repo,"repositories":[repo],"owners":{},"issues":0,"files":{}});
            for (name, text) in [
                ("records.json", "[]"),
                ("sources.json", "[]"),
                ("snapshots.json", snapshots),
            ] {
                fs::write(archive.join(name), text).expect("write");
                manifest["files"][name] = seed_json!(sha256_hex(text));
            }
            fs::write(archive.join("manifest.json"), manifest.to_string()).expect("manifest");
        };
        write("[]");
        assert!(migrate_graph(&cfg, &archive, "preflight").is_err());
        write(&snapshot);
        for action in ["preflight", "import", "verify", "activate"] {
            let report = migrate_graph(&cfg, &archive, action).expect("code only");
            assert_eq!(report["issues"], 0);
            assert_eq!(report["fileMemberships"], 1);
        }
        let db = open_index(&cfg).expect("reopen");
        assert!(
            db.view(repo, "abc123")
                .expect("code")
                .files
                .contains_key("src/lib.rs")
        );
    }
}

#[test]
fn repository_identity_copy_preserves_each_snapshot_and_reset_head() {
    let temp = TempDir::new().expect("repo");
    let cfg = config_for(temp.path());
    let db = open_index(&cfg).expect("graph");
    let write = |fingerprint: &str, day, dirty| {
        let path = format!("src/{fingerprint}.rs");
        let file = FileFacts {
            path: path.clone(),
            document: None,
            metadata: CodeSnapshotFile {
                language: "rust".into(),
                content_sha256: "hash".into(),
                parser_version: "v1".into(),
                query_pack_version: "v1".into(),
                analyzed: false,
                skip_reason: Some("limit".into()),
            },
        };
        CodeView {
            repo: "legacy".into(),
            revision: "same".into(),
            fingerprint: fingerprint.into(),
            observed: format!("2026-02-0{day}T00:00:00Z"),
            dirty,
            files: BTreeMap::from([(path, file)]),
            ..Default::default()
        }
        .persist(&db)
        .expect("persist");
    };
    write("first", 1, false);
    write("second", 2, false);
    assert_eq!(
        db.view("legacy", "same").expect("head").fingerprint,
        "second"
    );
    write("local", 3, true);
    write("first", 4, false);
    let selected = db.view("legacy", "same").expect("reset");
    assert_eq!(selected.fingerprint, "first");
    assert!(selected.files.contains_key("src/first.rs"));
    assert!(!selected.files.contains_key("src/second.rs"));
    migrate_code_repository_identity(&cfg, "legacy", "github:team/app").expect("migration");
    let rows=db.read("MATCH (s:Snapshot {repository:'github:team/app'})-[:INCLUDES]->(f:FileVersion) RETURN s.fingerprint,s.observed,s.dirty,f.path ORDER BY s.observed",vec![]).expect("rows");
    assert_eq!(rows.len(), 3);
    for (i, fingerprint) in ["first", "second", "local"].iter().enumerate() {
        assert_eq!(
            rows[i],
            vec![
                param(fingerprint),
                param(format!("2026-02-0{}T00:00:00Z", i + 1)),
                Param::Bool(i == 2),
                param(format!("src/{fingerprint}.rs"))
            ]
        );
    }
    assert_eq!(
        db.view("github:team/app", "").expect("head").fingerprint,
        "first"
    );
}

#[test]
fn okf_completion_does_not_backdate_observation() {
    let tmp = TempDir::new().expect("temp");
    let cfg = config_for(tmp.path());
    let mut input = sample_source();
    let completed = "2020-01-01T00:00:00Z"
        .parse::<DateTime<Utc>>()
        .expect("timestamp");
    input.issues[0].completed_at = Some(completed);
    let selection = IssueSelection {
        identifiers: vec!["COE-123".into()],
        ..Default::default()
    };
    let plan = plan_capture(&cfg, &input, &selection, true, false).expect("capture");
    write_capture_plan(&cfg, &plan, false).expect("write");
    let original = load_captures(&cfg, Some("COE-123"))
        .expect("source")
        .pop()
        .expect("capture");
    let id = keyed_id(&[
        &live_capture_owner(None),
        &original.issue.concept_id,
        &original.issue.source_hash,
    ]);
    let excerpt = SourceExcerpt {
        locator: "https://github.com/team/app/pull/3".into(),
        revision: "head".into(),
        origin: "fixture".into(),
        context: Default::default(),
        text: "Warning: Retain reconnect diagnostics until the handshake completes".into(),
    };
    let note = local_findings(&excerpt).pop().expect("note");
    let revision = open_index(&cfg)
        .expect("write")
        .write(|c| record_lesson(c, &id, &excerpt, &note))
        .expect("proposal");
    review_guidance(&cfg, "accept", Some(&revision), None).expect("accept");
    let observed = load_captures(&cfg, Some("COE-123")).expect("capture")[0]
        .issue
        .captured_at
        .clone();
    for _ in 0..2 {
        refresh_memory_index_from_okf(&cfg, &cfg.memory_root).expect("reindex");
        let capture = &load_captures(&cfg, Some("COE-123")).expect("capture")[0].issue;
        assert_eq!(capture.source_hash, original.issue.source_hash);
        assert!(
            brief(&cfg, "COE-123")
                .expect("brief")
                .contains(&note.finding)
        );
        assert_eq!(capture.captured_at, observed);
        assert_eq!(
            capture
                .completion_time
                .as_deref()
                .and_then(|v| v.parse().ok()),
            Some(completed)
        );
        let history =
            graph_history(&cfg, "COE-123", completed + chrono::Duration::days(1)).expect("history");
        assert_eq!(history, seed_json!([]));
    }
    review_guidance(&cfg, "retire", Some(&revision), None).expect("review after reindex");
    let before = Utc::now();
    let destination = TempDir::new().expect("destination");
    let cfg = config_for(destination.path());
    refresh_memory_index_from_okf(&cfg, &{
        let bundle = destination.path().join("incoming");
        copy_dir_recursive(&okf_fixture("okf-reindex"), &bundle);
        bundle
    })
    .expect("external");
    let imported = &load_captures(&cfg, Some("COE-123")).expect("import");
    assert!(
        imported
            .iter()
            .any(|v| v.issue.captured_at.parse::<DateTime<Utc>>().expect("time") >= before)
    );
}

#[test]
fn context_intersects_grant_and_request_on_each_claim_and_path() {
    let root = TempDir::new().expect("root");
    let cfg = config_for(root.path());
    let db = open_index(&cfg).expect("graph");
    let mut options = MemoryContextOptions::for_issue("APP-2", 4);
    options.explicit_includes.push("APP-1".into());
    options.scope.repo = Some("github:team/one".into());
    let render = |opts: &MemoryContextOptions, grant: &MemoryScopeFilter| {
        context_for_issue_with_options_and_scope(&cfg, &SourceFile::default(), opts, grant)
            .expect("context")
    };
    let mut first = None;
    for name in ["one", "two"] {
        let repo = format!("github:team/{name}");
        let mut source = archived_capture("APP-1");
        source.issue.scope_refs.push(KnowledgeScope {
            kind: KnowledgeScopeKind::Repository,
            id: repo.clone(),
            label: None,
        });
        source.issue.changed_files = vec![format!("exclusive-{name}.rs").into()];
        let id = keyed_id(&[&repo, &source.issue.concept_id, &source.issue.source_hash]);
        let excerpt = SourceExcerpt {
            locator: format!("https://github.com/team/{name}/pull/27"),
            revision: "fixture".into(),
            origin: "test".into(),
            context: Default::default(),
            text: format!("Warning: This private constraint belongs to repository {name}"),
        };
        let note = local_findings(&excerpt).pop().expect("note");
        let revision = db
            .write(|c| {
                source.insert(c, &repo, &repo)?;
                record_lesson(c, &id, &excerpt, &note)
            })
            .expect("insert");
        review_guidance(&cfg, "accept", Some(&revision), None).expect("accept");
        let result = render(&options, &MemoryScopeFilter::default());
        assert!(result.contains("repository one"));
        assert!(!result.contains("repository two"));
        if let Some(before) = &first {
            assert_eq!(before, &result)
        }
        first = Some(result);
    }
    let grant = MemoryScopeFilter {
        authorized_repositories: Some(BTreeSet::from(["github:team/one".into()])),
        ..Default::default()
    };
    options.scope.repo = Some("github:team/two".into());
    assert!(!render(&options, &grant).contains("private constraint"));
    options.scope = MemoryScopeFilter {
        max_visibility: Some(MemoryVisibility::Public),
        ..Default::default()
    };
    assert!(!render(&options, &MemoryScopeFilter::default()).contains("Reviewed guidance"));
    options.scope = MemoryScopeFilter::default();
    options.explicit_includes.clear();
    options.paths = vec!["exclusive-two.rs".into()];
    assert!(!render(&options, &grant).contains("APP-1"));
}

#[tokio::test]
async fn seed_uses_the_registered_repository_identity_and_remote_locator() {
    let temp = TempDir::new().expect("temp");
    let numeric = "github:repository:42";
    let named = "github:repository:team/app";
    let cfg = config_for(temp.path())
        .with_repository_remote_locator(numeric, "ssh://git@github.com/team/app.git");
    for (i, id) in [numeric, named].iter().enumerate() {
        let key = format!("CANON-{}", i + 1);
        open_index(&cfg)
            .expect("graph")
            .write(|c| archived_capture(&key).insert(c, id, id))
            .expect("capture");
        let job = seed_memory(
            &cfg,
            SeedRequest {
                action: "run",
                job: None,
                repository: Some(id),
                issues: &[],
                github: false,
                tracker: None,
                batch: 1,
                profile: None,
            },
        )
        .await
        .expect("job");
        assert_eq!(job["repository"], *id);
        assert_eq!(job["github_locator"], "team/app");
        assert_eq!(job["captures"].as_array().expect("captures").len(), 1);
        let rows = review_guidance(&cfg, "list", Some(&key), None).expect("proposals");
        assert_eq!(rows[0]["source"], "https://github.com/team/app/pull/27");
    }
    for remote in [
        "team/app",
        "git@github.com:team/app.git",
        "https://github.com/team/app.git",
        "github.com/team/app",
    ] {
        assert_eq!(github_locator(remote).expect("slug"), "team/app");
    }
    for remote in [
        "https://other.example/team/app",
        "https://token@github.com/team/app",
        "git@github.com:../app",
        "team/app?ref=bad",
    ] {
        assert!(github_locator(remote).is_err());
    }
    assert!(seed_slug(&cfg, "github:repository:77").is_err());
}
