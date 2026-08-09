use axum::Json;

use crate::domain::activity_log::ResourceType;
use crate::domain::conversion_job::{JobStatus, JobType};
use crate::domain::pdf_compressor::CompressionLevel;
use crate::presentation::dto::activity_log::{ActivityLogResponse, ListActivityLogsResponse};
use crate::presentation::dto::auth::{AuthResponse, RegisterRequest, UserResponse};
use crate::presentation::dto::conversion::{
    CompressPdfRequest, ConversionJobResponse, ExtractPdfTextRequest, ListJobsResponse,
    MergePdfRequest, SplitPdfRequest, UploadFileRequest, UploadImagesRequest,
};
use crate::presentation::handlers::{activity_log, auth, conversion, health, job_events, profile};
use crate::presentation::response::api::{ApiResponse, PaginationMeta};
use crate::presentation::response::error::ErrorResponse;
use utoipa::Modify;
use utoipa::OpenApi;
use utoipa::openapi::security::{HttpAuthScheme, HttpBuilder, SecurityScheme};

#[derive(OpenApi)]
#[openapi(
    info(
        title = "Task Tools API",
        version = "0.3.0",
        description = "REST API untuk konversi dan manipulasi file (PDF, Word, Image, Excel, PPT).\n\n\
            **Dokumentasi interaktif (Scalar):** buka `/scalar` di browser.\n\n\
            **OpenAPI spec (JSON):** `/openapi.json`\n\n\
            Autentikasi: Bearer JWT dari `POST /api/auth/login`."
    ),
    servers(
        (url = "/", description = "Local development"),
    ),
    modifiers(&SecurityAddon),
    paths(
        health::health_check,
        openapi_json,
        auth::register,
        auth::login,
        profile::me,
        activity_log::list_activity_logs,
        conversion::upload_pdf_to_word,
        conversion::upload_word_to_pdf,
        conversion::upload_image_to_pdf,
        conversion::upload_pdf_to_image,
        conversion::upload_excel_to_pdf,
        conversion::upload_ppt_to_pdf,
        conversion::upload_pdf_to_excel,
        conversion::upload_pdf_to_ppt,
        conversion::list_jobs,
        conversion::get_job,
        conversion::confirm_job,
        conversion::download_job,
        conversion::download_job_page,
        conversion::delete_job,
        job_events::stream_job_events,
        conversion::upload_compress_pdf,
        conversion::upload_merge_pdf,
        conversion::upload_extract_pdf_text,
        conversion::upload_split_pdf,
    ),
    components(schemas(
        RegisterRequest,
        AuthResponse,
        UserResponse,
        UploadFileRequest,
        UploadImagesRequest,
        CompressPdfRequest,
        MergePdfRequest,
        ExtractPdfTextRequest,
        SplitPdfRequest,
        ActivityLogResponse,
        ConversionJobResponse,
        ListActivityLogsResponse,
        ListJobsResponse,
        PaginationMeta,
        ResourceType,
        JobType,
        JobStatus,
        CompressionLevel,
        ApiResponse<AuthResponse>,
        ApiResponse<UserResponse>,
        ApiResponse<ConversionJobResponse>,
        ApiResponse<ListJobsResponse>,
        ApiResponse<ListActivityLogsResponse>,
        ErrorResponse,
    )),
    tags(
        (name = "Health", description = "Health check & OpenAPI spec"),
        (name = "Auth", description = "Register & login — dapatkan JWT access token"),
        (name = "Profile", description = "Profil user yang sedang login"),
        (name = "Activity Logs", description = "Riwayat aktivitas user"),
        (name = "Conversion", description = "Konversi file async (draft → confirm → download)"),
        (name = "PDF Tools", description = "Manipulasi PDF async — compress, merge, extract, split (MVP 4)"),
    )
)]
pub struct ApiDoc;

/// Raw OpenAPI 3.x JSON — dipakai Scalar, Postman, dan codegen tools.
#[utoipa::path(
    get,
    path = "/openapi.json",
    tag = "Health",
    responses(
        (status = 200, description = "OpenAPI 3.x specification (JSON)")
    )
)]
pub async fn openapi_json() -> Json<utoipa::openapi::OpenApi> {
    Json(ApiDoc::openapi())
}

struct SecurityAddon;

impl Modify for SecurityAddon {
    fn modify(&self, openapi: &mut utoipa::openapi::OpenApi) {
        let components = openapi.components.get_or_insert_with(Default::default);
        components.security_schemes.insert(
            "bearerAuth".to_string(),
            SecurityScheme::Http(
                HttpBuilder::new()
                    .scheme(HttpAuthScheme::Bearer)
                    .bearer_format("JWT")
                    .build(),
            ),
        );
    }
}
