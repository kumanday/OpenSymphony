//! One client-credentials session per orchestrator, shared by all Linear readers.
use std::time::Duration;

use reqwest::Client;
use serde::Deserialize;
use tokio::{
    sync::{Mutex, watch},
    time::Instant,
};

const TOKEN_ENDPOINT: &str = "https://api.linear.app/oauth/token";
const REFRESH_COOLDOWN: Duration = Duration::from_secs(60);

pub(crate) struct LinearOAuth {
    http: Client,
    endpoint: String,
    client_id: String,
    secret: String,
    authorization: watch::Sender<String>,
    next_refresh: Mutex<Option<Instant>>,
}

#[derive(Deserialize)]
struct TokenResponse {
    access_token: String,
}

impl LinearOAuth {
    #[cfg(test)]
    pub(crate) async fn test_session(endpoint: String) -> Self {
        Self::connect("id".into(), "secret".into(), endpoint)
            .await
            .expect("test session")
    }

    pub(crate) async fn new(client_id: String, secret: String) -> Result<Self, String> {
        Self::connect(client_id, secret, TOKEN_ENDPOINT.to_owned()).await
    }

    async fn connect(client_id: String, secret: String, endpoint: String) -> Result<Self, String> {
        let session = Self {
            http: Client::builder()
                .timeout(Duration::from_secs(8))
                .redirect(reqwest::redirect::Policy::none())
                .build()
                .map_err(|e| e.to_string())?,
            endpoint,
            client_id,
            secret,
            authorization: watch::Sender::new(String::new()),
            next_refresh: Mutex::new(None),
        };
        session.request_token().await?;
        Ok(session)
    }

    pub(crate) fn authorization(&self) -> String {
        self.authorization.borrow().clone()
    }

    async fn request_token(&self) -> Result<(), String> {
        // Linear revokes other app tokens in the workspace if scopes change.
        // Even read-only clients must use this same scope set.
        let response = self
            .http
            .post(&self.endpoint)
            .basic_auth(&self.client_id, Some(&self.secret))
            .form(&[
                ("grant_type", "client_credentials"),
                ("scope", "read,write"),
            ])
            .send()
            .await
            .map_err(|e| e.to_string())?;
        if !response.status().is_success() {
            return Err(format!(
                "Linear token endpoint returned HTTP {}",
                response.status()
            ));
        }
        let token: TokenResponse = response
            .json()
            .await
            .map_err(|_| "invalid Linear token response")?;
        let token = token.access_token.trim();
        if token.is_empty() {
            return Err("empty access token".to_owned());
        }
        self.authorization.send_replace(format!("Bearer {token}"));
        Ok(())
    }

    pub(super) async fn renew_rejected(&self, rejected: &str) -> bool {
        // Only rejected requests queue here. Normal reads never wait on token I/O.
        let mut next = self.next_refresh.lock().await;
        if self.authorization.borrow().as_str() != rejected {
            return true;
        }
        if next.is_some_and(|at| Instant::now() < at) {
            return false;
        }
        *next = Some(Instant::now() + REFRESH_COOLDOWN);
        match self.request_token().await {
            Ok(()) => {
                tracing::info!("renewed rejected Linear OAuth token");
                true
            }
            Err(error) => {
                tracing::warn!(%error, "failed to renew Linear OAuth token");
                false
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opensymphony_linear::{LinearClient, LinearConfig};
    use axum::{
        Json, Router,
        http::{HeaderMap, StatusCode},
        routing::post,
    };
    use serde_json::{Value, json};
    use std::sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    };

    #[tokio::test]
    async fn oauth_rejection_renews_once_across_readers_and_never_replays_writes() {
        for status in [StatusCode::OK, StatusCode::UNAUTHORIZED] {
            let tokens = Arc::new(AtomicUsize::new(0));
            let count = tokens.clone();
            let app = Router::new()
                .route("/token", post(move |body: String| {
                    let count = count.clone();
                    async move {
                        assert_eq!(body, "grant_type=client_credentials&scope=read%2Cwrite");
                        let index = count.fetch_add(1, Ordering::SeqCst);
                        Json(json!({"access_token": format!("test-{index}")}))
                    }
                }))
                .route("/graphql", post(move |headers: HeaderMap| async move {
                    if headers["authorization"] == "Bearer test-1" {
                        (StatusCode::OK, Json(json!({"data": {"ok":true}})))
                    } else if status == StatusCode::OK {
                        (status, Json(json!({"errors":[{"message":"Authentication required","extensions":{"code":"AUTHENTICATION_ERROR"}}]})))
                    } else {
                        (status, Json(json!({})))
                    }
                }));
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
                .await
                .expect("bind");
            let root = format!("http://{}", listener.local_addr().expect("address"));
            let server = tokio::spawn(async move { axum::serve(listener, app).await });
            let oauth = Arc::new(
                LinearOAuth::connect("id".into(), "secret".into(), format!("{root}/token"))
                    .await
                    .expect("initial token"),
            );
            let reader = || {
                let mut config = LinearConfig::new("static", "project");
                config.base_url = format!("{root}/graphql");
                config.active_states.push("Todo".into());
                config.terminal_states.push("Done".into());
                LinearClient::new(config).expect("client")
            };
            let query = "query Read { ok }";
            assert!(
                reader()
                    .execute_graphql::<Value>(query, Value::Null)
                    .await
                    .is_err()
            );
            let tracker = reader().with_oauth(Some(oauth.clone()));
            let graph = reader().with_oauth(Some(oauth.clone()));
            assert!(
                tracker
                    .execute_graphql::<Value>("mutation Write { ok }", Value::Null)
                    .await
                    .is_err()
            );
            assert_eq!(tokens.load(Ordering::SeqCst), 1);
            let (a, b) = tokio::join!(
                tracker.execute_graphql::<Value>(query, Value::Null),
                graph.execute_graphql::<Value>(query, Value::Null)
            );
            assert_eq!(a.expect("tracker")["ok"], true);
            assert_eq!(b.expect("graph")["ok"], true);
            assert_eq!(oauth.authorization(), "Bearer test-1");
            assert!(!oauth.renew_rejected("Bearer test-1").await);
            assert_eq!(tokens.load(Ordering::SeqCst), 2);
            server.abort();
        }
    }
}
