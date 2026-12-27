#![cfg(unix)]

use std::{path::PathBuf, process::Command};

use crate::opensymphony_control::{
    AgentServerStatus, ControlPlaneServer, DaemonSnapshot, DaemonState, DaemonStatus,
    IssueRuntimeState, IssueSnapshot, MetricsSnapshot, RecentEvent, RecentEventKind, SnapshotStore,
    WorkerOutcome,
};
use chrono::{TimeZone, Utc};
use tokio::net::TcpListener;

fn strip_ansi_controls(value: &str) -> String {
    let mut stripped = String::new();
    let mut chars = value.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\u{1b}' {
            stripped.push(ch);
            continue;
        }

        stripped.push(' ');
        for next in chars.by_ref() {
            if next.is_ascii_alphabetic() || next == '~' {
                break;
            }
        }
    }
    stripped
}

fn fixture_snapshot(step: u64) -> DaemonSnapshot {
    let now = Utc
        .with_ymd_and_hms(2026, 3, 21, 20, 0, 0)
        .single()
        .expect("fixture timestamp should be valid")
        + chrono::Duration::seconds(step as i64);
    DaemonSnapshot {
        generated_at: now,
        daemon: DaemonStatus {
            provider_observations: Vec::new(),
            state: DaemonState::Ready,
            last_poll_at: now,
            workspace_root: "/tmp/opensymphony".to_owned(),
            status_line: "ready".to_owned(),
        },
        agent_server: AgentServerStatus {
            reachable: true,
            base_url: "http://127.0.0.1:3000".to_owned(),
            conversation_count: 1,
            status_line: "healthy".to_owned(),
        },
        memory_server: Default::default(),
        metrics: MetricsSnapshot {
            running_issues: 1,
            retry_queue_depth: 0,
            input_tokens: 512,
            output_tokens: 512,
            cache_read_tokens: 256,
            total_tokens: 2048,
            total_cost_micros: 50_000,
        },
        issues: vec![IssueSnapshot {
            operator_interactions: Vec::new(),
            harness_capability: None,
            execution_profile: None,
            wait: None,
            issue_usage: None,
            identifier: "COE-271".to_owned(),
            title: "FrankenTUI operator client".to_owned(),
            tracker_state: "In Progress".to_owned(),
            runtime_state: IssueRuntimeState::Running,
            last_outcome: WorkerOutcome::Running,
            last_event_at: now,
            conversation_id_suffix: "conv-0".to_owned(),
            codex_thread_id: None,
            workspace_path_suffix: "workspace-0".to_owned(),
            branch_name: None,
            pr_url: None,
            project_id: None,
            project_slug: None,
            project_name: None,
            workspace_label: Some("workspace-0".to_owned()),
            retry_count: 0,
            release_reason: None,
            claimed_at: None,
            started_at: None,
            finished_at: None,
            turn_count: 0,
            max_turns: 0,
            runtime_seconds: 0,
            blocked: false,
            hierarchy_generation: None,
            hierarchy_blocked_reason: None,
            dispatch_reason: None,
            repository_binding: None,
            blocked_by: Vec::new(),
            server_base_url: Some("http://127.0.0.1:3000".to_owned()),
            transport_target: Some("loopback".to_owned()),
            http_auth_mode: Some("none".to_owned()),
            websocket_auth_mode: Some("none".to_owned()),
            websocket_query_param_name: None,
            recent_events: Vec::new(),
            modified_files: Vec::new(),
            input_tokens: 1024,
            output_tokens: 512,
            cache_read_tokens: 256,
            total_tokens: 2048,
            cancel_requested: false,
            cancel_acknowledged: false,
            cancel_failed: false,
            cancel_timed_out: false,
            cancel_reason: None,
            operator: None,
            detached: false,
        }],
        recent_events: vec![RecentEvent {
            happened_at: now,
            issue_identifier: Some("COE-271".to_owned()),
            kind: RecentEventKind::SnapshotPublished,
            summary: format!("published step {step}"),
        }],
    }
}

fn opensymphony_binary() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_opensymphony"))
}

#[cfg(target_os = "linux")]
fn shell_quote(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

fn scripted_tui_command(url: &str, exit_after_ms: u64) -> Command {
    let mut command = Command::new("script");
    #[cfg(target_os = "linux")]
    {
        let binary = opensymphony_binary();
        let command_line = format!(
            "{} tui --url {} --exit-after-ms {}",
            shell_quote(&binary.display().to_string()),
            shell_quote(url),
            exit_after_ms,
        );
        command
            .arg("-q")
            .arg("-e")
            .arg("-c")
            .arg(command_line)
            .arg("/dev/null");
    }
    #[cfg(not(target_os = "linux"))]
    {
        command
            .arg("-q")
            .arg("/dev/null")
            .arg(opensymphony_binary())
            .arg("tui")
            .arg("--url")
            .arg(url)
            .arg("--exit-after-ms")
            .arg(exit_after_ms.to_string());
    }
    command
}

#[test]
fn scripted_tui_exits_non_zero_when_control_plane_never_becomes_live() {
    let listener = std::net::TcpListener::bind("127.0.0.1:0").expect("probe listener should bind");
    let address = listener
        .local_addr()
        .expect("probe listener should expose its address");
    drop(listener);

    let output = scripted_tui_command(&format!("http://{address}/"), 900)
        .output()
        .expect("scripted tui should run");

    assert!(
        !output.status.success(),
        "expected scripted TUI attach to fail without a live control plane; stdout={}; stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
}

#[tokio::test]
async fn scripted_tui_exits_zero_after_healthy_attach() {
    let store = SnapshotStore::new(fixture_snapshot(0));
    let listener = TcpListener::bind("127.0.0.1:0")
        .await
        .expect("test listener should bind");
    let address = listener
        .local_addr()
        .expect("listener should expose an address");
    let server = ControlPlaneServer::new(store);
    let server_task = tokio::spawn(async move {
        server
            .serve(listener)
            .await
            .expect("control-plane server should run");
    });

    let output = tokio::task::spawn_blocking(move || {
        scripted_tui_command(&format!("http://{address}/"), 900).output()
    })
    .await
    .expect("scripted tui task should join")
    .expect("scripted tui should run");

    assert!(
        output.status.success(),
        "expected scripted TUI attach to succeed after the live stream comes up; stdout={}; stderr={}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    let stdout = String::from_utf8_lossy(&output.stdout);
    let visible_stdout = strip_ansi_controls(&stdout);
    if std::env::var_os("OPENSYMPHONY_PRINT_TUI_CAPTURE").is_some() {
        println!("{stdout}");
    }
    for expected in ["1.0k input (256 cache)", "512 output", "2.0k", "total"] {
        assert!(
            visible_stdout.contains(expected),
            "expected scripted TUI capture to include {expected:?}; stdout={stdout}"
        );
    }

    server_task.abort();
}
