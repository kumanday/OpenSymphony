//! Opt-in administrative requests. A renderer cannot supply a model endpoint,
//! a credential, a checkout path or a database query.
use super::{GatewayState, configured_memory, memory_graph_response};
use crate::opensymphony_memory::{
    MemoryConfig, MemoryError, SeedRequest, SeedSignal, review_guidance, seed_controlled, seed_jobs,
};
use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode},
};
use serde_json::{Value, json};
use std::sync::{Arc, Mutex};
use tokio::sync::watch;

#[derive(Default)]
pub(super) struct GraphAdmin {
    active: Mutex<Option<(String, watch::Sender<SeedSignal>)>>,
    last_error: Mutex<Option<String>>,
}
#[derive(serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Command {
    action: String,
    issue: Option<String>,
    path: Option<String>,
    as_of: Option<chrono::DateTime<chrono::Utc>>,
    repository: Option<String>,
    job: Option<String>,
    revision: Option<String>,
    replaces: Option<String>,
    #[serde(default)]
    github: bool,
    #[serde(default)]
    offset: usize,
}
type Failure = (StatusCode, Json<Value>);
fn failure() -> Failure {
    memory_graph_response(
        StatusCode::CONFLICT,
        "graph_admin_failed",
        "Check the selected source, revision, or active job and refresh.",
    )
}
fn authorized(headers: &HeaderMap, token: Option<&str>) -> bool {
    let Some(token) = token.filter(|t| t.len() >= 24) else {
        return false;
    };
    headers
        .get("authorization")
        .and_then(|h| h.to_str().ok())
        .and_then(|s| s.strip_prefix("Bearer "))
        == Some(token)
}

pub(super) async fn request(
    State(state): State<GatewayState>,
    headers: HeaderMap,
    Json(command): Json<Command>,
) -> Result<Json<Value>, Failure> {
    if !authorized(
        &headers,
        std::env::var("OPENSYMPHONY_MEMORY_ADMIN_TOKEN")
            .ok()
            .as_deref(),
    ) {
        return Err(memory_graph_response(
            StatusCode::FORBIDDEN,
            "admin_required",
            "Memory administration is unavailable.",
        ));
    }
    let config = configured_memory(&state)?.clone();
    let admin = state.graph_admin.clone();
    let handle = tokio::runtime::Handle::current();
    tokio::task::spawn_blocking(move || handle.block_on(apply(admin, config, command)))
        .await
        .map_err(|_| failure())?
        .map(Json)
        .map_err(|_| failure())
}
fn invalid() -> MemoryError {
    MemoryError::InvalidInput("unavailable memory administration action".into())
}
impl Command {
    fn seed(&self) -> SeedRequest<'_> {
        SeedRequest {
            action: &self.action,
            job: self.job.as_deref(),
            repository: self.repository.as_deref(),
            issues: &[],
            github: self.github,
            tracker: None,
            batch: 10,
            profile: None,
        }
    }
}
struct Slot(Arc<GraphAdmin>);
impl Drop for Slot {
    fn drop(&mut self) {
        if let Ok(mut active) = self.0.active.lock() {
            *active = None
        }
    }
}

async fn apply(
    admin: Arc<GraphAdmin>,
    config: MemoryConfig,
    command: Command,
) -> Result<Value, MemoryError> {
    match command.action.as_str() {
        "investigate" => crate::opensymphony_memory::graph_investigation(
            &config,
            command.issue.as_deref(),
            command.repository.as_deref().zip(command.path.as_deref()),
            command.as_of.unwrap_or_else(chrono::Utc::now),
        ),
        "list" => {
            let mut claims = review_guidance(&config, "list", None, None)?;
            let rows = claims.as_array_mut().ok_or_else(invalid)?;
            rows.retain(|r| {
                r["active"] == true
                    && matches!(
                        r["state"].as_str(),
                        Some("pending" | "accepted" | "disputed")
                    )
            });
            let count = rows.len();
            let items = rows
                .iter()
                .skip(command.offset)
                .take(15)
                .collect::<Vec<_>>();
            let jobs = seed_jobs(&config)?;
            let active = admin
                .active
                .lock()
                .map_err(|_| invalid())?
                .as_ref()
                .map(|(id, _)| id.clone());
            let failed = admin.last_error.lock().map_err(|_| invalid())?.clone();
            Ok(json!({"count":count,"items":items,"jobs":jobs,"active":active,"failed":failed}))
        }
        "accept" | "retire" | "reject" | "dispute" | "resolve" | "useful" | "outdated" => {
            review_guidance(
                &config,
                &command.action,
                command.revision.as_deref(),
                command.replaces.as_deref(),
            )
        }
        "preview" => seed_controlled(&config, command.seed(), None).await,
        "pause" | "cancel" => {
            let id = command.job.as_deref().ok_or_else(invalid)?;
            {
                let active = admin.active.lock().map_err(|_| invalid())?;
                if let Some((_, sender)) = active.as_ref().filter(|(key, _)| key == id) {
                    sender
                        .send(if command.action == "pause" {
                            SeedSignal::Pause
                        } else {
                            SeedSignal::Cancel
                        })
                        .map_err(|_| invalid())?;
                    return Ok(json!({"requested":command.action,"job":id}));
                }
            }
            seed_controlled(&config, command.seed(), None).await
        }
        "run" | "resume" | "retry" => {
            let id = command.job.clone().ok_or_else(invalid)?;
            if command.action == "run" {
                let preview = seed_controlled(
                    &config,
                    SeedRequest {
                        action: "preview",
                        ..command.seed()
                    },
                    None,
                )
                .await?;
                if preview["job"] != id {
                    return Err(invalid());
                }
            }
            let (sender, receiver) = watch::channel(SeedSignal::Continue);
            {
                let mut active = admin.active.lock().map_err(|_| invalid())?;
                if active.is_some() {
                    return Err(invalid());
                }
                *active = Some((id.clone(), sender));
            }
            let slot = Slot(admin.clone());
            *admin.last_error.lock().map_err(|_| invalid())? = None;
            let runtime = tokio::runtime::Handle::current();
            tokio::task::spawn_blocking(move || {
                let _guard = slot;
                if runtime
                    .block_on(seed_controlled(&config, command.seed(), Some(receiver)))
                    .is_err()
                    && let Ok(mut failed) = admin.last_error.lock()
                {
                    *failed = command.job;
                }
            });
            Ok(json!({"started":id}))
        }
        _ => Err(invalid()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn admin_requires_explicit_secret_and_disallows_request_profiles() {
        let mut headers = HeaderMap::new();
        let token = "fixture-token-long-enough-for-this-test";
        assert!(!authorized(&headers, None));
        headers.insert(
            "authorization",
            format!("Bearer {token}").parse().expect("header"),
        );
        assert!(authorized(&headers, Some(token)));
        assert!(!authorized(&headers, Some("different-secret-long-enough")));
        assert!(
            serde_json::from_value::<Command>(json!({"action":"run","profile":"/other"})).is_err()
        );
    }
}
