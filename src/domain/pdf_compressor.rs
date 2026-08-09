use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

type DynError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ToSchema)]
#[serde(rename_all = "snake_case")]
pub enum CompressionLevel {
    Low,
    Medium,
    High,
}

impl CompressionLevel {
    pub fn gs_setting(&self) -> &'static str {
        match self {
            Self::Low => "/printer",
            Self::Medium => "/ebook",
            Self::High => "/screen",
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
        }
    }

    pub fn parse_level(s: &str) -> Result<Self, String> {
        match s.to_lowercase().as_str() {
            "low" => Ok(Self::Low),
            "medium" => Ok(Self::Medium),
            "high" => Ok(Self::High),
            other => Err(format!(
                "invalid level '{}', valid: low, medium, high",
                other
            )),
        }
    }
}

#[async_trait::async_trait]
pub trait PdfCompressor: Send + Sync {
    async fn compress(&self, input: &[u8], level: CompressionLevel) -> Result<Vec<u8>, DynError>;
}
