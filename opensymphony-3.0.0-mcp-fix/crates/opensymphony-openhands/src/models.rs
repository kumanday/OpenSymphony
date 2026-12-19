use std::{collections::BTreeMap, fmt};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Deserializer, Serialize, Serializer, ser::SerializeMap};
use serde_json::{Value, json};
use uuid::Uuid;

fn default_true() -> bool {
    true
}

pub const LLM_SUMMARIZING_CONDENSER_KIND: &str = "LLMSummarizingCondenser";
pub const LLM_SUMMARIZING_CONDENSER_USAGE_ID: &str = "condenser";

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WorkspaceConfig {
    pub working_dir: String,
    pub kind: String,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConfirmationPolicy {
    pub kind: String,
}

#[derive(Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct LlmConfig {
    pub model: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub api_key: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub base_url: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub usage_id: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub extra_headers: Option<BTreeMap<String, String>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub litellm_extra_body: Option<BTreeMap<String, Value>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stream: Option<bool>,
}

impl LlmConfig {
    pub fn with_usage_id(&self, usage_id: impl Into<String>) -> Self {
        let mut cloned = self.clone();
        cloned.usage_id = Some(usage_id.into());
        cloned
    }
}

impl fmt::Debug for LlmConfig {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = formatter.debug_struct("LlmConfig");
        debug.field("model", &self.model);
        debug.field("api_key", &self.api_key.as_ref().map(|_| "<redacted>"));
        debug.field("base_url", &self.base_url);
        debug.field("usage_id", &self.usage_id);
        debug.field(
            "extra_headers",
            &self.extra_headers.as_ref().map(|_| "<redacted>"),
        );
        debug.field("litellm_extra_body", &self.litellm_extra_body);
        debug.field("stream", &self.stream);
        debug.finish()
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct CondenserConfig {
    pub kind: String,
    pub llm: LlmConfig,
    pub max_size: u64,
    pub keep_first: u64,
}

impl CondenserConfig {
    pub fn llm_summarizing(llm: LlmConfig, max_size: u64, keep_first: u64) -> Self {
        Self {
            kind: LLM_SUMMARIZING_CONDENSER_KIND.to_string(),
            llm: llm.with_usage_id(LLM_SUMMARIZING_CONDENSER_USAGE_ID),
            max_size,
            keep_first,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ToolConfig {
    pub name: String,
    #[serde(default)]
    pub params: BTreeMap<String, Value>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AgentConfig {
    pub kind: String,
    pub llm: LlmConfig,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub condenser: Option<CondenserConfig>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tools: Option<Vec<ToolConfig>>,
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        serialize_with = "serialize_mcp_config"
    )]
    pub mcp_config: Option<BTreeMap<String, Value>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub include_default_tools: Option<Vec<String>>,
}

pub(crate) fn mcp_server_entries(config: &BTreeMap<String, Value>) -> Vec<&Value> {
    config
        .get("mcpServers")
        .and_then(Value::as_object)
        .map(|servers| servers.values().collect())
        .unwrap_or_else(|| config.values().collect())
}

fn serialize_mcp_config<S>(
    config: &Option<BTreeMap<String, Value>>,
    serializer: S,
) -> Result<S::Ok, S::Error>
where
    S: Serializer,
{
    match config {
        Some(config) => {
            let normalized = config
                .get("mcpServers")
                .and_then(Value::as_object)
                .map(|servers| {
                    servers
                        .iter()
                        .map(|(name, config)| (name.clone(), config.clone()))
                        .collect()
                })
                .unwrap_or_else(|| config.clone());
            normalized.serialize(serializer)
        }
        None => serializer.serialize_none(),
    }
}

fn redact_mcp_server_headers<'a>(servers: impl Iterator<Item = &'a mut Value>) {
    for server in servers {
        if let Some(server) = server.as_object_mut() {
            server.remove("headers");
        }
    }
}

pub(crate) fn mcp_server_entry<'a>(
    config: &'a BTreeMap<String, Value>,
    name: &str,
) -> Option<&'a Value> {
    config
        .get("mcpServers")
        .and_then(Value::as_object)
        .and_then(|servers| servers.get(name))
        .or_else(|| config.get(name))
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConversationCreateRequest {
    pub conversation_id: Uuid,
    pub workspace: WorkspaceConfig,
    pub persistence_dir: String,
    pub max_iterations: u32,
    pub stuck_detection: bool,
    pub confirmation_policy: ConfirmationPolicy,
    pub agent: AgentConfig,
}

impl ConversationCreateRequest {
    pub fn without_mcp_credentials(&self) -> Self {
        let mut redacted = self.clone();
        if let Some(mcp_config) = redacted.agent.mcp_config.as_mut() {
            if let Some(servers) = mcp_config.get_mut("mcpServers").and_then(Value::as_object_mut) {
                redact_mcp_server_headers(servers.values_mut());
            } else {
                redact_mcp_server_headers(mcp_config.values_mut());
            }
        }
        redacted
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DoctorProbeConfig {
    pub max_iterations: u32,
    pub stuck_detection: bool,
    pub confirmation_policy_kind: String,
    pub agent_kind: String,
    pub model: Option<String>,
    pub api_key: Option<String>,
    pub base_url: Option<String>,
}

impl Default for DoctorProbeConfig {
    fn default() -> Self {
        Self {
            max_iterations: 4,
            stuck_detection: true,
            confirmation_policy_kind: "NeverConfirm".to_string(),
            agent_kind: "Agent".to_string(),
            model: None,
            api_key: None,
            base_url: None,
        }
    }
}

impl ConversationCreateRequest {
    pub fn doctor_probe(
        working_dir: impl Into<String>,
        persistence_dir: impl Into<String>,
        model: Option<String>,
        api_key: Option<String>,
    ) -> Self {
        Self::doctor_probe_with_config(
            working_dir,
            persistence_dir,
            DoctorProbeConfig {
                model,
                api_key,
                ..DoctorProbeConfig::default()
            },
        )
    }

    pub fn doctor_probe_with_config(
        working_dir: impl Into<String>,
        persistence_dir: impl Into<String>,
        config: DoctorProbeConfig,
    ) -> Self {
        let model = config.model.unwrap_or_else(|| "openai/gpt-5.4".to_string());
        Self {
            conversation_id: Uuid::new_v4(),
            workspace: WorkspaceConfig {
                working_dir: working_dir.into(),
                kind: "LocalWorkspace".to_string(),
            },
            persistence_dir: persistence_dir.into(),
            max_iterations: config.max_iterations,
            stuck_detection: config.stuck_detection,
            confirmation_policy: ConfirmationPolicy {
                kind: config.confirmation_policy_kind,
            },
            agent: AgentConfig {
                kind: config.agent_kind,
                llm: LlmConfig {
                    model,
                    api_key: config.api_key,
                    base_url: config.base_url,
                    usage_id: None,
                    extra_headers: None,
                    litellm_extra_body: None,
                    stream: None,
                },
                condenser: None,
                tools: None,
                mcp_config: None,
                include_default_tools: None,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct Conversation {
    #[serde(alias = "id")]
    pub conversation_id: Uuid,
    pub workspace: WorkspaceConfig,
    pub persistence_dir: String,
    pub max_iterations: u32,
    pub stuck_detection: bool,
    pub execution_status: String,
    pub confirmation_policy: ConfirmationPolicy,
    pub agent: AgentConfig,
    /// Conversation statistics including token usage (stats.usage_to_metrics.default.accumulated_token_usage)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub stats: Option<Value>,
}

impl Conversation {
    pub fn without_mcp_credentials(&self) -> Self {
        let mut redacted = self.clone();
        if let Some(mcp_config) = redacted.agent.mcp_config.as_mut() {
            if let Some(servers) = mcp_config.get_mut("mcpServers").and_then(Value::as_object_mut) {
                redact_mcp_server_headers(servers.values_mut());
            } else {
                redact_mcp_server_headers(mcp_config.values_mut());
            }
        }
        redacted
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct TextContent {
    pub r#type: String,
    pub text: String,
    #[serde(default)]
    pub cache_prompt: bool,
}

impl TextContent {
    pub fn text(value: impl Into<String>) -> Self {
        Self {
            r#type: "text".to_string(),
            text: value.into(),
            cache_prompt: false,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SendMessageRequest {
    pub role: String,
    pub content: Vec<TextContent>,
    #[serde(default)]
    pub run: bool,
}

impl SendMessageRequest {
    pub fn user_text(value: impl Into<String>) -> Self {
        Self {
            role: "user".to_string(),
            content: vec![TextContent::text(value)],
            run: false,
        }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize, PartialEq, Eq)]
pub struct ConversationRunRequest {}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct AcceptedResponse {
    #[serde(default = "default_true")]
    pub success: bool,
}

impl AcceptedResponse {
    pub fn accepted() -> Self {
        Self { success: true }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct ConversationStateUpdatePayload {
    #[serde(default)]
    pub execution_status: Option<String>,
    #[serde(default)]
    pub state_delta: Value,
}

#[derive(Debug, Clone, PartialEq)]
pub struct EventEnvelope {
    pub id: String,
    pub timestamp: DateTime<Utc>,
    pub source: String,
    pub kind: String,
    pub payload: Value,
    pub key: Option<String>,
    pub value: Option<Value>,
}

impl EventEnvelope {
    pub fn new(
        id: impl Into<String>,
        timestamp: DateTime<Utc>,
        source: impl Into<String>,
        kind: impl Into<String>,
        payload: Value,
    ) -> Self {
        Self {
            id: id.into(),
            timestamp,
            source: source.into(),
            kind: kind.into(),
            payload,
            key: None,
            value: None,
        }
    }

    pub fn state_update(id: impl Into<String>, execution_status: impl Into<String>) -> Self {
        let execution_status = execution_status.into();
        Self {
            id: id.into(),
            timestamp: Utc::now(),
            source: "runtime".to_string(),
            kind: "ConversationStateUpdateEvent".to_string(),
            payload: json!({
                "execution_status": execution_status,
                "state_delta": {
                    "execution_status": execution_status,
                },
            }),
            key: None,
            value: None,
        }
    }
}

impl Serialize for EventEnvelope {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let mut map = serializer.serialize_map(None)?;
        map.serialize_entry("id", &self.id)?;
        map.serialize_entry("timestamp", &self.timestamp.to_rfc3339())?;
        map.serialize_entry("source", &self.source)?;
        map.serialize_entry("kind", &self.kind)?;
        if let Some(key) = &self.key {
            map.serialize_entry("key", key)?;
        }
        if let Some(value) = &self.value {
            map.serialize_entry("value", value)?;
        }

        match &self.payload {
            Value::Object(payload) => {
                for (key, value) in payload {
                    map.serialize_entry(key, value)?;
                }
            }
            Value::Null => {}
            other => {
                map.serialize_entry("payload", other)?;
            }
        }

        map.end()
    }
}

impl<'de> Deserialize<'de> for EventEnvelope {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let mut raw = serde_json::Map::<String, Value>::deserialize(deserializer)?;
        let id = take_required_string(&mut raw, "id")?;
        let timestamp = take_required_timestamp(&mut raw, "timestamp")?;
        let source = take_optional_string(&mut raw, "source").unwrap_or_default();
        let kind = take_required_string(&mut raw, "kind")?;
        let key = take_optional_string(&mut raw, "key");
        let value = raw.remove("value");
        let nested_payload = raw.remove("payload");
        let payload = match (nested_payload, raw.is_empty()) {
            (Some(Value::Object(payload)), true) => Value::Object(payload),
            (Some(Value::Null), true) | (None, true) => Value::Object(raw),
            (Some(payload), true) => payload,
            (Some(payload), false) => {
                raw.insert("payload".to_string(), payload);
                Value::Object(raw)
            }
            (None, false) => Value::Object(raw),
        };

        Ok(Self {
            id,
            timestamp,
            source,
            kind,
            payload,
            key,
            value,
        })
    }
}

fn take_required_string<E>(
    raw: &mut serde_json::Map<String, Value>,
    field: &str,
) -> Result<String, E>
where
    E: serde::de::Error,
{
    raw.remove(field)
        .ok_or_else(|| E::custom(format!("missing required field `{field}`")))?
        .as_str()
        .map(ToOwned::to_owned)
        .ok_or_else(|| E::custom(format!("expected `{field}` to be a string")))
}

fn take_optional_string(raw: &mut serde_json::Map<String, Value>, field: &str) -> Option<String> {
    raw.remove(field)
        .and_then(|value| value.as_str().map(ToOwned::to_owned))
}

fn take_required_timestamp<E>(
    raw: &mut serde_json::Map<String, Value>,
    field: &str,
) -> Result<DateTime<Utc>, E>
where
    E: serde::de::Error,
{
    let value = raw
        .remove(field)
        .ok_or_else(|| E::custom(format!("missing required field `{field}`")))?;
    let raw_timestamp = value
        .as_str()
        .ok_or_else(|| E::custom(format!("expected `{field}` to be a string timestamp")))?;

    if let Ok(timestamp) = DateTime::parse_from_rfc3339(raw_timestamp) {
        return Ok(timestamp.with_timezone(&Utc));
    }

    chrono::NaiveDateTime::parse_from_str(raw_timestamp, "%Y-%m-%dT%H:%M:%S%.f")
        .map(|naive| DateTime::from_naive_utc_and_offset(naive, Utc))
        .map_err(E::custom)
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct SearchConversationEventsResponse {
    #[serde(alias = "items")]
    pub events: Vec<EventEnvelope>,
    #[serde(default)]
    pub next_page_id: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn conversation_create_request_serializes_minimal_contract() {
        let request = ConversationCreateRequest {
            conversation_id: Uuid::parse_str("11111111-2222-3333-4444-555555555555")
                .expect("uuid should parse"),
            workspace: WorkspaceConfig {
                working_dir: "/tmp/workspace".to_string(),
                kind: "LocalWorkspace".to_string(),
            },
            persistence_dir: "/tmp/workspace/.opensymphony/openhands".to_string(),
            max_iterations: 7,
            stuck_detection: true,
            confirmation_policy: ConfirmationPolicy {
                kind: "NeverConfirm".to_string(),
            },
            agent: AgentConfig {
                kind: "Agent".to_string(),
                llm: LlmConfig {
                    model: "fake-model".to_string(),
                    api_key: Some("fake-key".to_string()),
                    base_url: None,
                    usage_id: None,
                    extra_headers: None,
                    litellm_extra_body: None,
                    stream: None,
                },
                condenser: None,
                tools: None,
                mcp_config: None,
                include_default_tools: None,
            },
        };

        let value = serde_json::to_value(&request).expect("request should serialize");

        assert_eq!(
            value,
            json!({
                "conversation_id": "11111111-2222-3333-4444-555555555555",
                "workspace": {
                    "working_dir": "/tmp/workspace",
                    "kind": "LocalWorkspace",
                },
                "persistence_dir": "/tmp/workspace/.opensymphony/openhands",
                "max_iterations": 7,
                "stuck_detection": true,
                "confirmation_policy": {
                    "kind": "NeverConfirm",
                },
                "agent": {
                    "kind": "Agent",
                    "llm": {
                        "model": "fake-model",
                        "api_key": "fake-key",
                    },
                },
            })
        );

        let mut request_with_memory = request.clone();
        request_with_memory.agent.mcp_config = Some(BTreeMap::from([(
            "mcpServers".to_owned(),
            json!({
                "opensymphony-memory": {
                    "url": "http://127.0.0.1:8765/mcp",
                    "headers": { "Authorization": "Bearer worker-secret" }
                }
            }),
        )]));
        let payload = serde_json::to_value(&request_with_memory).expect("request should serialize");
        assert!(payload["agent"]["mcp_config"].get("mcpServers").is_none());
        assert_eq!(
            payload["agent"]["mcp_config"]["opensymphony-memory"]["url"],
            "http://127.0.0.1:8765/mcp",
            "wrapped legacy MCP config must serialize to the agent-server format"
        );
        let redacted = request_with_memory.without_mcp_credentials();
        assert_eq!(
            request_with_memory
                .agent
                .mcp_config
                .as_ref()
                .and_then(|config| {
                    config["mcpServers"]["opensymphony-memory"]["headers"]["Authorization"]
                        .as_str()
                }),
            Some("Bearer worker-secret")
        );
        assert!(
            redacted
                .agent
                .mcp_config
                .as_ref()
                .is_some_and(|config| {
                    config["mcpServers"]["opensymphony-memory"]
                        .get("headers")
                        .is_none()
                })
        );

        let conversation = Conversation {
            conversation_id: request_with_memory.conversation_id,
            workspace: request_with_memory.workspace.clone(),
            persistence_dir: request_with_memory.persistence_dir.clone(),
            max_iterations: request_with_memory.max_iterations,
            stuck_detection: request_with_memory.stuck_detection,
            execution_status: "idle".to_owned(),
            confirmation_policy: request_with_memory.confirmation_policy.clone(),
            agent: request_with_memory.agent.clone(),
            stats: None,
        };
        let redacted_conversation = conversation.without_mcp_credentials();
        assert!(
            redacted_conversation
                .agent
                .mcp_config
                .as_ref()
                .is_some_and(|config| {
                    config["mcpServers"]["opensymphony-memory"]
                        .get("headers")
                        .is_none()
                })
        );

        let legacy_wrapped = BTreeMap::from([(
            "mcpServers".to_owned(),
            json!({
                "opensymphony-memory": {
                    "headers": { "Authorization": "Bearer legacy-secret" }
                }
            }),
        )]);
        let legacy_request = ConversationCreateRequest {
            agent: AgentConfig {
                mcp_config: Some(legacy_wrapped),
                ..request_with_memory.agent.clone()
            },
            ..request_with_memory.clone()
        };
        assert!(
            !serde_json::to_string(&legacy_request.without_mcp_credentials())
                .expect("legacy request should serialize")
                .contains("legacy-secret")
        );
    }

    #[test]
    fn llm_config_debug_redacts_api_key() {
        let llm = LlmConfig {
            model: "openai/gpt-5.2-codex".to_string(),
            api_key: Some("oauth-access-token".to_string()),
            base_url: Some("https://chatgpt.com/backend-api/codex".to_string()),
            usage_id: None,
            extra_headers: Some(BTreeMap::from([
                ("chatgpt-account-id".to_string(), "account-123".to_string()),
                ("originator".to_string(), "codex_cli_rs".to_string()),
            ])),
            litellm_extra_body: Some(BTreeMap::from([("store".to_string(), json!(false))])),
            stream: Some(true),
        };

        let rendered = format!("{llm:?}");

        assert!(rendered.contains("<redacted>"));
        assert!(!rendered.contains("oauth-access-token"));
        assert!(!rendered.contains("account-123"));
        assert!(!rendered.contains("chatgpt-account-id"));
        assert!(!rendered.contains("codex_cli_rs"));
    }

    #[test]
    fn conversation_create_request_serializes_subscription_llm_contract() {
        let request = ConversationCreateRequest {
            conversation_id: Uuid::parse_str("11111111-2222-3333-4444-555555555555")
                .expect("uuid should parse"),
            workspace: WorkspaceConfig {
                working_dir: "/tmp/workspace".to_string(),
                kind: "LocalWorkspace".to_string(),
            },
            persistence_dir: "/tmp/workspace/.opensymphony/openhands".to_string(),
            max_iterations: 7,
            stuck_detection: true,
            confirmation_policy: ConfirmationPolicy {
                kind: "NeverConfirm".to_string(),
            },
            agent: AgentConfig {
                kind: "Agent".to_string(),
                llm: LlmConfig {
                    model: "openai/gpt-5.2-codex".to_string(),
                    api_key: Some("oauth-access-token".to_string()),
                    base_url: Some("https://chatgpt.com/backend-api/codex".to_string()),
                    usage_id: None,
                    extra_headers: Some(BTreeMap::from([
                        (
                            "OpenAI-Beta".to_string(),
                            "responses=experimental".to_string(),
                        ),
                        ("chatgpt-account-id".to_string(), "account-123".to_string()),
                        ("originator".to_string(), "codex_cli_rs".to_string()),
                    ])),
                    litellm_extra_body: Some(BTreeMap::from([("store".to_string(), json!(false))])),
                    stream: Some(true),
                },
                condenser: None,
                tools: None,
                mcp_config: None,
                include_default_tools: None,
            },
        };

        let value = serde_json::to_value(&request).expect("request should serialize");

        assert_eq!(value["agent"]["llm"]["model"], "openai/gpt-5.2-codex");
        assert_eq!(
            value["agent"]["llm"]["base_url"],
            "https://chatgpt.com/backend-api/codex"
        );
        assert_eq!(value["agent"]["llm"]["api_key"], "oauth-access-token");
        assert_eq!(value["agent"]["llm"]["stream"], true);
        assert_eq!(
            value["agent"]["llm"]["extra_headers"]["originator"],
            "codex_cli_rs"
        );
        assert_eq!(
            value["agent"]["llm"]["extra_headers"]["OpenAI-Beta"],
            "responses=experimental"
        );
        assert_eq!(value["agent"]["llm"]["litellm_extra_body"]["store"], false);
    }

    #[test]
    fn conversation_run_request_serializes_to_empty_object() {
        let value = serde_json::to_value(ConversationRunRequest::default())
            .expect("request should serialize");

        assert_eq!(value, json!({}));
    }

    #[test]
    fn conversation_create_request_serializes_optional_condenser() {
        let request = ConversationCreateRequest {
            conversation_id: Uuid::parse_str("11111111-2222-3333-4444-555555555555")
                .expect("uuid should parse"),
            workspace: WorkspaceConfig {
                working_dir: "/tmp/workspace".to_string(),
                kind: "LocalWorkspace".to_string(),
            },
            persistence_dir: "/tmp/workspace/.opensymphony/openhands".to_string(),
            max_iterations: 7,
            stuck_detection: true,
            confirmation_policy: ConfirmationPolicy {
                kind: "NeverConfirm".to_string(),
            },
            agent: AgentConfig {
                kind: "Agent".to_string(),
                llm: LlmConfig {
                    model: "fake-model".to_string(),
                    api_key: Some("fake-key".to_string()),
                    base_url: Some("https://example.com/v1".to_string()),
                    usage_id: None,
                    extra_headers: None,
                    litellm_extra_body: None,
                    stream: None,
                },
                condenser: Some(CondenserConfig::llm_summarizing(
                    LlmConfig {
                        model: "fake-model".to_string(),
                        api_key: Some("fake-key".to_string()),
                        base_url: Some("https://example.com/v1".to_string()),
                        usage_id: None,
                        extra_headers: None,
                        litellm_extra_body: None,
                        stream: None,
                    },
                    240,
                    2,
                )),
                tools: None,
                mcp_config: None,
                include_default_tools: None,
            },
        };

        let value = serde_json::to_value(&request).expect("request should serialize");

        assert_eq!(
            value["agent"]["condenser"],
            json!({
                "kind": "LLMSummarizingCondenser",
                "llm": {
                    "model": "fake-model",
                    "api_key": "fake-key",
                    "base_url": "https://example.com/v1",
                    "usage_id": "condenser",
                },
                "max_size": 240,
                "keep_first": 2,
            })
        );
    }

    #[test]
    fn conversation_create_request_serializes_agent_tool_config_when_present() {
        let request = ConversationCreateRequest {
            conversation_id: Uuid::parse_str("11111111-2222-3333-4444-555555555555")
                .expect("uuid should parse"),
            workspace: WorkspaceConfig {
                working_dir: "/tmp/workspace".to_string(),
                kind: "LocalWorkspace".to_string(),
            },
            persistence_dir: "/tmp/workspace/.opensymphony/openhands".to_string(),
            max_iterations: 7,
            stuck_detection: true,
            confirmation_policy: ConfirmationPolicy {
                kind: "NeverConfirm".to_string(),
            },
            agent: AgentConfig {
                kind: "Agent".to_string(),
                llm: LlmConfig {
                    model: "fake-model".to_string(),
                    api_key: Some("fake-key".to_string()),
                    base_url: Some("https://example.com/v1".to_string()),
                    usage_id: None,
                    extra_headers: None,
                    litellm_extra_body: None,
                    stream: None,
                },
                condenser: None,
                tools: Some(vec![
                    ToolConfig {
                        name: "terminal".to_string(),
                        params: BTreeMap::new(),
                    },
                    ToolConfig {
                        name: "browser_tool_set".to_string(),
                        params: BTreeMap::from([(
                            "start_url".to_string(),
                            Value::String("https://example.com".to_string()),
                        )]),
                    },
                ]),
                mcp_config: None,
                include_default_tools: Some(vec![
                    "FinishTool".to_string(),
                    "ThinkTool".to_string(),
                ]),
            },
        };

        let value = serde_json::to_value(&request).expect("request should serialize");

        assert_eq!(
            value["agent"],
            json!({
                "kind": "Agent",
                "llm": {
                    "model": "fake-model",
                    "api_key": "fake-key",
                    "base_url": "https://example.com/v1",
                },
                "tools": [
                    {
                        "name": "terminal",
                        "params": {},
                    },
                    {
                        "name": "browser_tool_set",
                        "params": {
                            "start_url": "https://example.com",
                        },
                    },
                ],
                "include_default_tools": ["FinishTool", "ThinkTool"],
            })
        );
    }

    #[test]
    fn event_envelope_deserializes_flattened_agent_server_events() {
        let value = json!({
            "id": "evt-message",
            "timestamp": "2026-03-23T12:07:58.942514",
            "source": "user",
            "kind": "MessageEvent",
            "llm_message": {
                "role": "user",
                "content": [
                    {
                        "type": "text",
                        "text": "hello",
                        "cache_prompt": false,
                    }
                ],
                "thinking_blocks": [],
            },
            "activated_skills": [],
            "extended_content": [],
        });

        let event: EventEnvelope =
            serde_json::from_value(value).expect("flattened event should decode");

        assert_eq!(event.kind, "MessageEvent");
        assert_eq!(
            event
                .payload
                .get("llm_message")
                .and_then(|value| value.get("content"))
                .and_then(Value::as_array)
                .and_then(|content| content.first())
                .and_then(|entry| entry.get("text"))
                .and_then(Value::as_str),
            Some("hello")
        );
    }

    #[test]
    fn event_envelope_round_trips_nested_payload_state_updates() {
        let event = EventEnvelope::state_update("evt-state", "finished");

        let encoded = serde_json::to_value(&event).expect("event should encode");
        assert_eq!(
            encoded,
            json!({
                "id": "evt-state",
                "timestamp": event.timestamp.to_rfc3339(),
                "source": "runtime",
                "kind": "ConversationStateUpdateEvent",
                "execution_status": "finished",
                "state_delta": {
                    "execution_status": "finished",
                },
            })
        );

        let decoded: EventEnvelope =
            serde_json::from_value(encoded).expect("state update should decode");
        assert_eq!(
            decoded.payload,
            json!({
                "execution_status": "finished",
                "state_delta": {
                    "execution_status": "finished",
                },
            })
        );
    }
}
