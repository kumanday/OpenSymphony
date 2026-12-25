use std::fmt;

use serde::{Deserialize, Serialize};

/// Provider speed tier for model-backed workers, ordered by cost.
///
/// This is an independent routing dimension: the model, a profile or a user's
/// interactive preferences never select it.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum ServiceTier {
    #[default]
    Standard,
    Fast,
    Ultrafast,
}

impl ServiceTier {
    pub const SUPPORTED: &'static str = "`standard`, `fast` or `ultrafast`";

    pub fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "standard" => Some(Self::Standard),
            "fast" => Some(Self::Fast),
            "ultrafast" => Some(Self::Ultrafast),
            _ => None,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Standard => "standard",
            Self::Fast => "fast",
            Self::Ultrafast => "ultrafast",
        }
    }
}

impl fmt::Display for ServiceTier {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

/// What a worker asked the provider for and what the harness confirmed before
/// inference started.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExecutionProfile {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub requested_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub effective_model: Option<String>,
    pub requested_service_tier: ServiceTier,
    pub effective_service_tier: ServiceTier,
    /// Which setting selected the requested tier.
    pub service_tier_source: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<String>,
}

impl ExecutionProfile {
    pub fn summary(&self) -> String {
        format!(
            "model {}, service tier {} ({}), reasoning effort {}",
            self.effective_model
                .as_deref()
                .or(self.requested_model.as_deref())
                .unwrap_or("harness default"),
            self.effective_service_tier,
            self.service_tier_source,
            self.reasoning_effort
                .as_deref()
                .unwrap_or("harness default"),
        )
    }
}
