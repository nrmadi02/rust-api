use serde::{Deserialize, Deserializer, Serialize};
use utoipa::{IntoParams, ToSchema};

use crate::domain::conversion_job::{ConversionJob, JobStatus, JobType};
use crate::presentation::response::api::PaginationMeta;

#[derive(Debug, ToSchema)]
pub struct UploadFileRequest {
    #[schema(value_type = String)]
    pub file: String,
}

#[derive(Debug, ToSchema)]
pub struct UploadImagesRequest {
    #[schema(value_type = Vec<String>)]
    pub files: Vec<String>,

    #[schema(value_type = Option<String>, example = "0,2,1")]
    pub order: Option<String>,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(
    title = "CompressPdfRequest",
    description = "Multipart upload: file (PDF) + level (low|medium|high)"
)]
pub struct CompressPdfRequest {
    #[schema(value_type = String, format = Binary)]
    pub file: String,

    #[schema(value_type = String, example = "medium")]
    pub level: String,
}

#[derive(Debug, ToSchema)]
#[schema(
    title = "MergePdfRequest",
    description = "Multipart upload: multiple `file` (PDF) fields + optional comma-separated `order` of 0-based indices"
)]
pub struct MergePdfRequest {
    #[schema(value_type = Vec<String>, format = Binary)]
    pub files: Vec<String>,

    #[schema(value_type = Option<String>, example = "2,0,1")]
    pub order: Option<String>,
}

#[derive(Debug, ToSchema)]
#[schema(
    title = "ExtractPdfTextRequest",
    description = "Multipart upload: satu file PDF `file`"
)]
pub struct ExtractPdfTextRequest {
    #[schema(value_type = String, format = Binary)]
    pub file: String,
}

#[derive(Debug, ToSchema)]
#[schema(
    title = "SplitPdfRequest",
    description = "Multipart upload: satu file PDF `file` + `ranges` (comma-separated 1-based inclusive page ranges)"
)]
pub struct SplitPdfRequest {
    #[schema(value_type = String, format = Binary)]
    pub file: String,

    #[schema(value_type = String, example = "1-3,5,7-9")]
    pub ranges: String,
}

fn deserialize_optional_job_status<'de, D>(deserializer: D) -> Result<Option<JobStatus>, D::Error>
where
    D: Deserializer<'de>,
{
    let s: Option<String> = Option::deserialize(deserializer)?;
    match s {
        None => Ok(None),
        Some(val) => {
            let status = match val.to_lowercase().as_str() {
                "draft" => JobStatus::Draft,
                "processing" => JobStatus::Processing,
                "queued" => JobStatus::Queued,
                "done" => JobStatus::Done,
                "failed" => JobStatus::Failed,
                other => {
                    return Err(serde::de::Error::custom(format!(
                        "invalid status '{}', valid values: draft, processing, queued, done, failed",
                        other
                    )));
                }
            };
            Ok(Some(status))
        }
    }
}

#[derive(Debug, Deserialize, IntoParams)]
#[into_params(parameter_in = Query)]
pub struct ListJobsQuery {
    pub page: Option<u32>,
    pub per_page: Option<u32>,
    #[param(
        value_type = Option<JobStatus>,
        example = "done",
        nullable = true
    )]
    #[serde(default, deserialize_with = "deserialize_optional_job_status")]
    pub status: Option<JobStatus>,
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ConversionJobResponse {
    pub id: uuid::Uuid,
    pub job_type: JobType,
    pub status: JobStatus,
    pub download_url: Option<String>,
    pub input_file: String,
    pub output_file: Option<String>,
    pub error_message: Option<String>,
    pub duration_ms: Option<i32>,
    pub metadata: Option<serde_json::Value>,
    pub created_at: chrono::DateTime<chrono::Utc>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

impl From<ConversionJob> for ConversionJobResponse {
    fn from(job: ConversionJob) -> Self {
        let download_url = (job.status == JobStatus::Done)
            .then(|| format!("/api/v1/convert/jobs/{}/download", job.id));

        Self {
            id: job.id,
            job_type: job.job_type,
            status: job.status,
            download_url,
            input_file: job.input_file,
            output_file: job.output_file,
            error_message: job.error_message,
            duration_ms: job.duration_ms,
            metadata: job.metadata,
            created_at: job.created_at,
            updated_at: job.updated_at,
        }
    }
}

#[derive(Debug, Serialize, ToSchema)]
pub struct ListJobsResponse {
    pub items: Vec<ConversionJobResponse>,
    pub pagination: PaginationMeta,
}
