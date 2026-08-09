use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};
use serde_json::Value as JsonValue;
use sqlx::FromRow;
use utoipa::ToSchema;
use uuid::Uuid;

/// Sanitize a user-supplied filename before it is persisted in activity-log metadata.
///
/// Strips control characters (incl. `\r\n` / `\0`) to prevent log forging, and caps
/// the length to 255 chars so an attacker cannot bloat the DB with megabyte-long names.
/// This is a defense-in-depth measure: JSON encoding already escapes quotes, so there
/// is no injection here — but raw `metadata->>'file_name'` consumers are protected.
fn sanitize_file_name(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_control())
        .take(255)
        .collect()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, sqlx::Type, ToSchema)]
#[sqlx(type_name = "text", rename_all = "snake_case")]
pub enum ResourceType {
    ConversionJob,
    User,
    File,
    Webhook,
}

impl ResourceType {
    pub fn as_str(&self) -> &str {
        match self {
            ResourceType::ConversionJob => "conversion_job",
            ResourceType::User => "user",
            ResourceType::File => "file",
            ResourceType::Webhook => "webhook",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, FromRow)]
pub struct ActivityLog {
    pub id: Uuid,
    pub user_id: Uuid,
    pub action: String,
    pub resource_type: Option<ResourceType>,
    pub resource_id: Option<Uuid>,
    pub ip_address: Option<String>,
    pub user_agent: Option<String>,
    pub metadata: Option<JsonValue>,
    pub created_at: DateTime<Utc>,
}

impl ActivityLog {
    pub fn new(
        user_id: Uuid,
        action: impl Into<String>,
        resource_type: Option<ResourceType>,
        resource_id: Option<Uuid>,
    ) -> Self {
        Self {
            id: Uuid::new_v4(),
            user_id,
            action: action.into(),
            resource_type,
            resource_id,
            ip_address: None,
            user_agent: None,
            metadata: None,
            created_at: Utc::now(),
        }
    }

    pub fn with_ip_address(mut self, ip: impl Into<String>) -> Self {
        self.ip_address = Some(ip.into());
        self
    }

    pub fn with_user_agent(mut self, ua: impl Into<String>) -> Self {
        self.user_agent = Some(ua.into());
        self
    }

    pub fn with_metadata(mut self, metadata: JsonValue) -> Self {
        self.metadata = Some(metadata);
        self
    }

    pub fn upload_file(
        user_id: Uuid,
        job_id: Uuid,
        file_name: &str,
        file_size: i64,
        page_count: usize,
    ) -> Self {
        let metadata = serde_json::json!({
            "file_name": sanitize_file_name(file_name),
            "file_size_bytes": file_size,
            "page_count": page_count,
        });

        Self::new(
            user_id,
            "upload_pdf",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn upload_word_file(user_id: Uuid, job_id: Uuid, file_name: &str, file_size: i64) -> Self {
        let metadata = serde_json::json!({
            "file_name": sanitize_file_name(file_name),
            "file_size_bytes": file_size,
        });

        Self::new(
            user_id,
            "upload_word",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn upload_images(user_id: Uuid, job_id: Uuid, image_count: usize, total_size: i64) -> Self {
        let metadata = serde_json::json!({
            "image_count": image_count,
            "total_size_bytes": total_size,
        });

        Self::new(
            user_id,
            "upload_images",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn upload_pdf_to_image(
        user_id: Uuid,
        job_id: Uuid,
        file_name: &str,
        file_size: i64,
        page_count: usize,
    ) -> Self {
        let metadata = serde_json::json!({
            "file_name": sanitize_file_name(file_name),
            "file_size_bytes": file_size,
            "page_count": page_count,
        });

        Self::new(
            user_id,
            "upload_pdf_to_image",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn upload_excel_file(user_id: Uuid, job_id: Uuid, file_name: &str, file_size: i64) -> Self {
        let metadata = serde_json::json!({
            "file_name": sanitize_file_name(file_name),
            "file_size_bytes": file_size,
        });

        Self::new(
            user_id,
            "upload_excel",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn upload_ppt_file(user_id: Uuid, job_id: Uuid, file_name: &str, file_size: i64) -> Self {
        let metadata = serde_json::json!({
            "file_name": sanitize_file_name(file_name),
            "file_size_bytes": file_size,
        });

        Self::new(
            user_id,
            "upload_ppt",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn upload_pdf_to_excel(
        user_id: Uuid,
        job_id: Uuid,
        file_name: &str,
        file_size: i64,
        page_count: usize,
    ) -> Self {
        let metadata = serde_json::json!({
            "file_name": sanitize_file_name(file_name),
            "file_size_bytes": file_size,
            "page_count": page_count,
        });

        Self::new(
            user_id,
            "upload_pdf_to_excel",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn upload_pdf_to_ppt(
        user_id: Uuid,
        job_id: Uuid,
        file_name: &str,
        file_size: i64,
        page_count: usize,
    ) -> Self {
        let metadata = serde_json::json!({
            "file_name": sanitize_file_name(file_name),
            "file_size_bytes": file_size,
            "page_count": page_count,
        });

        Self::new(
            user_id,
            "upload_pdf_to_ppt",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn compress_pdf(
        user_id: Uuid,
        job_id: Uuid,
        file_name: &str,
        original_size: i64,
        compressed_size: i64,
        level: &str,
        page_count: usize,
    ) -> Self {
        let metadata = serde_json::json!({
            "file_name": sanitize_file_name(file_name),
            "original_size_bytes": original_size,
            "compressed_size_bytes": compressed_size,
            "compression_level": level,
            "page_count": page_count,
        });

        Self::new(
            user_id,
            "compress_pdf",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn merge_pdf(
        user_id: Uuid,
        job_id: Uuid,
        file_count: usize,
        total_pages: usize,
        input_size_bytes: i64,
        merged_size_bytes: i64,
    ) -> Self {
        let metadata = serde_json::json!({
            "file_count": file_count,
            "total_pages": total_pages,
            "input_size_bytes": input_size_bytes,
            "merged_size_bytes": merged_size_bytes,
        });

        Self::new(
            user_id,
            "merge_pdf",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn extract_pdf_text(
        user_id: Uuid,
        job_id: Uuid,
        file_name: &str,
        page_count: usize,
        char_count: usize,
        byte_count: i64,
        input_size_bytes: i64,
    ) -> Self {
        let metadata = serde_json::json!({
            "file_name": sanitize_file_name(file_name),
            "page_count": page_count,
            "char_count": char_count,
            "byte_count": byte_count,
            "input_size_bytes": input_size_bytes,
        });

        Self::new(
            user_id,
            "extract_pdf_text",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn split_pdf(
        user_id: Uuid,
        job_id: Uuid,
        file_name: &str,
        page_count: usize,
        part_count: usize,
        input_size_bytes: i64,
        zip_size_bytes: i64,
        ranges: &[String],
    ) -> Self {
        let metadata = serde_json::json!({
            "file_name": sanitize_file_name(file_name),
            "page_count": page_count,
            "part_count": part_count,
            "input_size_bytes": input_size_bytes,
            "zip_size_bytes": zip_size_bytes,
            "ranges": ranges,
        });

        Self::new(
            user_id,
            "split_pdf",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn download_file(user_id: Uuid, job_id: Uuid, file_name: &str) -> Self {
        let metadata = serde_json::json!({
            "file_name": sanitize_file_name(file_name),
        });

        Self::new(
            user_id,
            "download_file",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
        .with_metadata(metadata)
    }

    pub fn delete_job(user_id: Uuid, job_id: Uuid) -> Self {
        Self::new(
            user_id,
            "delete_job",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
    }

    pub fn confirm_job(user_id: Uuid, job_id: Uuid) -> Self {
        Self::new(
            user_id,
            "confirm_job",
            Some(ResourceType::ConversionJob),
            Some(job_id),
        )
    }

    pub fn login(user_id: Uuid, success: bool) -> Self {
        let action = if success {
            "login_success"
        } else {
            "login_failed"
        };
        let metadata = serde_json::json!({
            "success": success,
        });

        Self::new(user_id, action, Some(ResourceType::User), Some(user_id)).with_metadata(metadata)
    }

    pub fn logout(user_id: Uuid) -> Self {
        Self::new(user_id, "logout", Some(ResourceType::User), Some(user_id))
    }
}

type DynError = Box<dyn std::error::Error + Send + Sync>;

#[async_trait::async_trait]
pub trait ActivityLogRepository: Send + Sync {
    async fn log_activity(&self, log: &ActivityLog) -> Result<(), DynError>;
    async fn find_by_user(
        &self,
        user_id: Uuid,
        page: u32,
        per_page: u32,
        action: Option<&str>,
    ) -> Result<(Vec<ActivityLog>, u64), DynError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sanitize_strips_control_characters() {
        let input = "eva\r\nX-Spoofed: 1\x00.bin";
        let out = sanitize_file_name(input);
        assert!(!out.contains('\r'), "CR stripped");
        assert!(!out.contains('\n'), "LF stripped");
        assert!(!out.contains('\0'), "NUL stripped");
        assert_eq!(out, "evaX-Spoofed: 1.bin");
    }

    #[test]
    fn sanitize_caps_length() {
        let long = "a".repeat(1000);
        let out = sanitize_file_name(&long);
        assert_eq!(out.len(), 255, "filename capped to 255 chars");
    }

    #[test]
    fn sanitize_keeps_normal_filename() {
        let input = "invoice_2024-01-15.pdf";
        assert_eq!(sanitize_file_name(input), input);
    }

    #[test]
    fn sanitize_keeps_unicode() {
        let input = "faktur_januari.pdf";
        assert_eq!(sanitize_file_name(input), input);
    }

    #[test]
    fn upload_file_builder_sanitizes_filename_in_metadata() {
        let user_id = Uuid::new_v4();
        let job_id = Uuid::new_v4();
        let log = ActivityLog::upload_file(user_id, job_id, "evil\r\nforged.bin", 100, 1);
        let metadata = log.metadata.expect("metadata present");
        let stored = metadata.get("file_name").and_then(|v| v.as_str()).expect("file_name");
        assert!(!stored.contains('\r'), "CR not stored in metadata");
        assert!(!stored.contains('\n'), "LF not stored in metadata");
    }
}
