use axum::Json;
use axum::body::Body;
use axum::extract::rejection::QueryRejection;
use axum::extract::{Multipart, Path, Query, State};
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{Response, StatusCode};
use axum::response::{IntoResponse, Redirect};
use uuid::Uuid;

use crate::domain::activity_log::ActivityLog;
use crate::domain::conversion_job::JobType;
use crate::domain::pdf_compressor::CompressionLevel;
use crate::presentation::dto::conversion::{
    CompressPdfRequest, ConversionJobResponse, ExtractPdfTextRequest, ListJobsQuery,
    ListJobsResponse, MergePdfRequest, SplitPdfRequest, UploadFileRequest, UploadImagesRequest,
};
use crate::presentation::middleware::auth::AuthUser;
use crate::presentation::response::api::{ApiResponse, PaginationMeta};
use crate::presentation::response::error::AppError;
use crate::presentation::state::AppState;

#[utoipa::path(
    post,
    path = "/api/v1/convert/pdf-to-word",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = UploadFileRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "PDF uploaded and draft conversion job created", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Bad request"),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_pdf_to_word(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (file_bytes, filename) = read_uploaded_file(&mut multipart).await?;

    let result = state
        .conversion_service
        .upload_pdf_to_word(auth.user_id, &file_bytes, &filename)
        .await?;

    let body = ApiResponse::success(
        true,
        "PDF uploaded successfully".to_string(),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    post,
    path = "/api/v1/convert/word-to-pdf",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = UploadFileRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "Word file uploaded and draft conversion job created", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Bad request"),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_word_to_pdf(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (file_bytes, filename) = read_uploaded_file(&mut multipart).await?;

    let result = state
        .conversion_service
        .upload_word_to_pdf(auth.user_id, &file_bytes, &filename)
        .await?;

    let body = ApiResponse::success(
        true,
        "Word file uploaded successfully".to_string(),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    post,
    path = "/api/v1/convert/image-to-pdf",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = UploadImagesRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "Images uploaded and draft conversion job created", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Bad request"),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_image_to_pdf(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (files, order) = read_uploaded_images(&mut multipart).await?;

    let order_ref = order.as_deref();
    let result = state
        .conversion_service
        .upload_image_to_pdf(auth.user_id, &files, order_ref)
        .await?;

    let body = ApiResponse::success(
        true,
        format!("{} image(s) uploaded successfully", files.len()),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    post,
    path = "/api/v1/convert/excel-to-pdf",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = UploadFileRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "Excel file uploaded and draft conversion job created", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Bad request"),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_excel_to_pdf(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (file_bytes, filename) = read_uploaded_file(&mut multipart).await?;

    let result = state
        .conversion_service
        .upload_excel_to_pdf(auth.user_id, &file_bytes, &filename)
        .await?;

    let body = ApiResponse::success(
        true,
        "Excel file uploaded successfully".to_string(),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    post,
    path = "/api/v1/convert/ppt-to-pdf",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = UploadFileRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "PPT file uploaded and draft conversion job created", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Bad request"),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_ppt_to_pdf(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (file_bytes, filename) = read_uploaded_file(&mut multipart).await?;

    let result = state
        .conversion_service
        .upload_ppt_to_pdf(auth.user_id, &file_bytes, &filename)
        .await?;

    let body = ApiResponse::success(
        true,
        "PPT file uploaded successfully".to_string(),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    post,
    path = "/api/v1/convert/pdf-to-excel",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = UploadFileRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "PDF uploaded and draft pdf-to-excel job created", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Bad request"),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_pdf_to_excel(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (file_bytes, filename) = read_uploaded_file(&mut multipart).await?;

    let result = state
        .conversion_service
        .upload_pdf_to_excel(auth.user_id, &file_bytes, &filename)
        .await?;

    let body = ApiResponse::success(
        true,
        "PDF uploaded successfully".to_string(),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    post,
    path = "/api/v1/convert/pdf-to-ppt",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = UploadFileRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "PDF uploaded and draft pdf-to-ppt job created", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Bad request"),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_pdf_to_ppt(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (file_bytes, filename) = read_uploaded_file(&mut multipart).await?;

    let result = state
        .conversion_service
        .upload_pdf_to_ppt(auth.user_id, &file_bytes, &filename)
        .await?;

    let body = ApiResponse::success(
        true,
        "PDF uploaded successfully".to_string(),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    get,
    path = "/api/v1/convert/jobs",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    params(ListJobsQuery),
    responses(
        (status = 200, description = "Conversion jobs retrieved successfully", body = inline(ApiResponse<ListJobsResponse>)),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn list_jobs(
    auth: AuthUser,
    State(state): State<AppState>,
    query: Result<Query<ListJobsQuery>, QueryRejection>,
) -> Result<Json<ApiResponse<ListJobsResponse>>, AppError> {
    let Query(query) = query.map_err(|err| {
        AppError::custom(StatusCode::BAD_REQUEST, "INVALID_QUERY", err.to_string())
    })?;
    let page = query.page.unwrap_or(1).max(1);
    let per_page = query.per_page.unwrap_or(10).clamp(1, 100);

    let (jobs, total) = state
        .conversion_service
        .list_my_conversion_jobs(auth.user_id, page, per_page, query.status)
        .await?;

    let items = jobs.into_iter().map(ConversionJobResponse::from).collect();
    let response = ListJobsResponse {
        items,
        pagination: PaginationMeta::from_offset(page, per_page, total),
    };

    Ok(Json(ApiResponse::success(
        true,
        "Conversion jobs retrieved successfully".to_string(),
        response,
    )))
}

#[utoipa::path(
    get,
    path = "/api/v1/convert/jobs/{id}",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    params(
        ("id" = Uuid, Path, description = "Conversion job id"),
    ),
    responses(
        (status = 200, description = "Conversion job retrieved successfully", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Job not found"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn get_job(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<ConversionJobResponse>>, AppError> {
    let job = state
        .conversion_service
        .get_conversion_job_status(id, auth.user_id)
        .await?;

    Ok(Json(ApiResponse::success(
        true,
        "Conversion job retrieved successfully".to_string(),
        ConversionJobResponse::from(job),
    )))
}

#[utoipa::path(
    get,
    path = "/api/v1/convert/jobs/{id}/download",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    params(
        ("id" = Uuid, Path, description = "Conversion job id"),
    ),
    responses(
        (status = 200, description = "Converted file downloaded successfully"),
        (status = 400, description = "Job is not done yet"),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Job not found"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn download_job(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Response<Body>, AppError> {
    // Ownership + status + output_file checks (kept; also verifies the job is downloadable).
    let job = state
        .conversion_service
        .get_downloadable_job(auth.user_id, id)
        .await?;

    let file_name = format!("converted-{}.{}", job.id, job.job_type.output_extension());
    let content_type = content_type_for(job.job_type);

    // Hybrid download (ADR-0005): presigned-URL redirect for S3, proxy fallback for local.
    let key = state.storage.output_relative_path(job.id, job.job_type);
    match state
        .storage
        .presigned_download_url(&key, DEFAULT_PRESIGN_TTL_SECS)
        .await
    {
        Ok(Some(url)) => {
            log_activity_best_effort(&state, auth.user_id, job.id, &file_name).await;
            // 302 redirect — client downloads directly from S3/RustFS.
            return Ok(Redirect::temporary(&url).into_response());
        }
        Ok(None) | Err(_) => {
            log_activity_best_effort(&state, auth.user_id, job.id, &file_name).await;
            // Fallback: proxy stream bytes from storage (local mode OR presign error).
            let bytes = state
                .storage
                .read_output(job.id, job.job_type)
                .await
                .map_err(|_| AppError::NotFound)?;

            return Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, content_type)
                .header(
                    CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{}\"", file_name),
                )
                .body(Body::from(bytes))
                .map_err(|_| AppError::InternalServerError);
        }
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/convert/jobs/{id}/confirm",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    params(
        ("id" = Uuid, Path, description = "Conversion job id"),
    ),
    responses(
        (status = 202, description = "Draft job confirmed and conversion queued", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Job is not in draft status"),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Job not found"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn confirm_job(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    let job = state
        .conversion_service
        .enqueue_conversion_job(id, auth.user_id)
        .await?;

    let body = ApiResponse::success(
        true,
        "Conversion job confirmed and queued".to_string(),
        ConversionJobResponse::from(job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    delete,
    path = "/api/v1/convert/jobs/{id}",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    params(
        ("id" = Uuid, Path, description = "Conversion job id"),
    ),
    responses(
        (status = 200, description = "Draft conversion job deleted successfully", body = inline(ApiResponse<serde_json::Value>)),
        (status = 400, description = "Job is not in draft status"),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Job not found"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn delete_job(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<Json<ApiResponse<serde_json::Value>>, AppError> {
    state
        .conversion_service
        .delete_draft_job(id, auth.user_id)
        .await?;

    Ok(Json(ApiResponse::success(
        true,
        "Draft conversion job deleted successfully".to_string(),
        serde_json::json!({ "id": id }),
    )))
}

#[utoipa::path(
    post,
    path = "/api/v1/convert/pdf-to-image",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = UploadFileRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "PDF uploaded and draft pdf-to-image job created", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Bad request"),
        (status = 401, description = "Unauthorized"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_pdf_to_image(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (file_bytes, filename) = read_uploaded_file(&mut multipart).await?;

    let result = state
        .conversion_service
        .upload_pdf_to_image(auth.user_id, &file_bytes, &filename)
        .await?;

    let body = ApiResponse::success(
        true,
        "PDF uploaded successfully".to_string(),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    get,
    path = "/api/v1/convert/jobs/{id}/pages/{page}",
    tag = "Conversion",
    security(
        ("bearerAuth" = []),
    ),
    params(
        ("id" = Uuid, Path, description = "Conversion job id"),
        ("page" = u32, Path, description = "Page number (1-indexed)"),
    ),
    responses(
        (status = 200, description = "Page image downloaded successfully"),
        (status = 400, description = "Invalid page number"),
        (status = 401, description = "Unauthorized"),
        (status = 404, description = "Job or page not found"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn download_job_page(
    auth: AuthUser,
    State(state): State<AppState>,
    Path((id, page)): Path<(Uuid, u32)>,
) -> Result<Response<Body>, AppError> {
    if page == 0 {
        return Err(AppError::custom(
            StatusCode::BAD_REQUEST,
            "INVALID_PAGE",
            "Page number must be >= 1".to_string(),
        ));
    }

    // Ownership + status checks (kept). Page image bytes only fetched in the proxy fallback.
    let job = state
        .conversion_service
        .get_downloadable_job(auth.user_id, id)
        .await?;

    let file_name = format!("page_{:03}.png", page);

    // Hybrid download (ADR-0005): presigned-URL redirect for S3, proxy fallback for local.
    let key = format!("outputs/{}/pages/page_{:03}.png", job.id, page);
    match state
        .storage
        .presigned_download_url(&key, DEFAULT_PRESIGN_TTL_SECS)
        .await
    {
        Ok(Some(url)) => {
            log_activity_best_effort(&state, auth.user_id, job.id, &file_name).await;
            // 302 redirect — client downloads the page image directly from S3/RustFS.
            return Ok(Redirect::temporary(&url).into_response());
        }
        Ok(None) | Err(_) => {
            log_activity_best_effort(&state, auth.user_id, job.id, &file_name).await;
            // Fallback: proxy stream bytes from storage (local mode OR presign error).
            let bytes = state
                .storage
                .read_page_image(job.id, page)
                .await
                .map_err(|_| AppError::NotFound)?;

            return Response::builder()
                .status(StatusCode::OK)
                .header(CONTENT_TYPE, "image/png")
                .header(
                    CONTENT_DISPOSITION,
                    format!("attachment; filename=\"{}\"", file_name),
                )
                .body(Body::from(bytes))
                .map_err(|_| AppError::InternalServerError);
        }
    }
}

#[utoipa::path(
    post,
    path = "/api/v1/tools/compress-pdf",
    tag = "PDF Tools",
    summary = "Compress PDF",
    description = "Upload PDF dan buat job kompresi async (Draft). Konversi dijalankan di background; status via GET /jobs/{id} atau SSE events. Response 202 berisi job_id.",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = CompressPdfRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "PDF accepted and compression job created (draft)", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Invalid file, missing field, or invalid compression level"),
        (status = 401, description = "Unauthorized — JWT required"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_compress_pdf(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (file_bytes, filename, level) = read_compress_pdf_upload(&mut multipart).await?;

    let result = state
        .conversion_service
        .create_compress_pdf_draft(auth.user_id, &file_bytes, &filename, level)
        .await?;

    let body = ApiResponse::success(
        true,
        "PDF accepted and compression job created".to_string(),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    post,
    path = "/api/v1/tools/merge-pdf",
    tag = "PDF Tools",
    summary = "Merge PDF",
    description = "Upload beberapa file PDF (satu atau lebih field `file`) plus field `order` opsional (indeks 0-based, comma-separated). Job dibuat async (Draft); konversi di background, status via GET /jobs/{id} atau SSE.",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = MergePdfRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "PDFs accepted and merge job created (draft)", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Invalid file, missing field, or invalid order"),
        (status = 401, description = "Unauthorized — JWT required"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_merge_pdf(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (files, order) = read_uploaded_pdfs(&mut multipart).await?;

    let order_ref = order.as_deref();
    let result = state
        .conversion_service
        .create_merge_pdf_draft(auth.user_id, &files, order_ref)
        .await?;

    let body = ApiResponse::success(
        true,
        "PDFs accepted and merge job created".to_string(),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    post,
    path = "/api/v1/tools/pdf-extract-text",
    tag = "PDF Tools",
    summary = "Extract PDF text",
    description = "Upload satu file PDF dan buat job ekstraksi teks async (Draft). Konversi di background; status via GET /jobs/{id} atau SSE.",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = ExtractPdfTextRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "PDF accepted and text extraction job created (draft)", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Invalid file, missing field, or unreadable PDF"),
        (status = 401, description = "Unauthorized — JWT required"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_extract_pdf_text(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (file_bytes, filename) = read_uploaded_file(&mut multipart).await?;

    let result = state
        .conversion_service
        .create_extract_pdf_text_draft(auth.user_id, &file_bytes, &filename)
        .await?;

    let body = ApiResponse::success(
        true,
        "PDF accepted and text extraction job created".to_string(),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

#[utoipa::path(
    post,
    path = "/api/v1/tools/split-pdf",
    tag = "PDF Tools",
    summary = "Split PDF",
    description = "Upload satu file PDF + `ranges` (comma-separated 1-based inclusive page ranges). Job dibuat async (Draft); konversi di background, hasilnya ZIP via GET /jobs/{id}/download setelah `done`.",
    security(
        ("bearerAuth" = []),
    ),
    request_body(content = SplitPdfRequest, content_type = "multipart/form-data"),
    responses(
        (status = 202, description = "PDF accepted and split job created (draft)", body = inline(ApiResponse<ConversionJobResponse>)),
        (status = 400, description = "Invalid file, missing field, or invalid ranges"),
        (status = 401, description = "Unauthorized — JWT required"),
        (status = 500, description = "Internal server error"),
    )
)]
pub async fn upload_split_pdf(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError> {
    let (file_bytes, filename, ranges) = read_split_pdf_upload(&mut multipart).await?;

    let result = state
        .conversion_service
        .create_split_pdf_draft(auth.user_id, &file_bytes, &filename, &ranges)
        .await?;

    let body = ApiResponse::success(
        true,
        "PDF accepted and split job created".to_string(),
        ConversionJobResponse::from(result.job),
    );

    Ok((StatusCode::ACCEPTED, Json(body)))
}

/// Presigned-URL TTL used by the hybrid download handlers. The orchestrator wires the
/// configured `s3_presign_ttl_secs` onto `AppState.config`; until then we use this default.
const DEFAULT_PRESIGN_TTL_SECS: u64 = 300;

/// Map a job type to the response Content-Type for its converted output.
fn content_type_for(job_type: JobType) -> &'static str {
    match job_type {
        JobType::PdfToWord => {
            "application/vnd.openxmlformats-officedocument.wordprocessingml.document"
        }
        JobType::PdfToExcel => {
            "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"
        }
        JobType::PdfToPpt => {
            "application/vnd.openxmlformats-officedocument.presentationml.presentation"
        }
        JobType::WordToPdf | JobType::ImageToPdf | JobType::CompressPdf | JobType::MergePdf => {
            "application/pdf"
        }
        JobType::ExtractPdfText => "text/plain; charset=utf-8",
        JobType::ExcelToPdf | JobType::PptToPdf => "application/pdf",
        JobType::PdfToImage | JobType::SplitPdf => "application/zip",
    }
}

/// Best-effort download activity logging used by both presigned-redirect and proxy paths.
async fn log_activity_best_effort(state: &AppState, user_id: Uuid, job_id: Uuid, file_name: &str) {
    let activity = ActivityLog::download_file(user_id, job_id, file_name);
    state.activity_log_service.log_activity(activity).await;
}

async fn read_uploaded_file(multipart: &mut Multipart) -> Result<(Vec<u8>, String), AppError> {
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| multipart_error(err.to_string()))?
    {
        if field.name() != Some("file") {
            continue;
        }

        let filename = field.file_name().unwrap_or("upload.pdf").to_string();
        let bytes = field
            .bytes()
            .await
            .map_err(|err| multipart_error(err.to_string()))?;

        return Ok((bytes.to_vec(), filename));
    }

    Err(AppError::custom(
        StatusCode::BAD_REQUEST,
        "FILE_REQUIRED",
        "Multipart field `file` is required",
    ))
}

async fn read_compress_pdf_upload(
    multipart: &mut Multipart,
) -> Result<(Vec<u8>, String, CompressionLevel), AppError> {
    let mut file_bytes: Option<Vec<u8>> = None;
    let mut filename = "upload.pdf".to_string();
    let mut level: Option<CompressionLevel> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| multipart_error(err.to_string()))?
    {
        match field.name() {
            Some("file") => {
                filename = field.file_name().unwrap_or("upload.pdf").to_string();
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|err| multipart_error(err.to_string()))?;
                file_bytes = Some(bytes.to_vec());
            }
            Some("level") => {
                let text = field
                    .text()
                    .await
                    .map_err(|err| multipart_error(err.to_string()))?;
                level = Some(CompressionLevel::parse_level(&text).map_err(|msg| {
                    AppError::custom(StatusCode::BAD_REQUEST, "INVALID_LEVEL", msg)
                })?);
            }
            _ => {}
        }
    }

    let file_bytes = file_bytes.ok_or_else(|| {
        AppError::custom(
            StatusCode::BAD_REQUEST,
            "FILE_REQUIRED",
            "Multipart field `file` is required",
        )
    })?;
    let level = level.ok_or_else(|| {
        AppError::custom(
            StatusCode::BAD_REQUEST,
            "LEVEL_REQUIRED",
            "Multipart field `level` is required (low|medium|high)",
        )
    })?;

    Ok((file_bytes, filename, level))
}

async fn read_split_pdf_upload(
    multipart: &mut Multipart,
) -> Result<(Vec<u8>, String, String), AppError> {
    let mut file_bytes: Option<Vec<u8>> = None;
    let mut filename = "upload.pdf".to_string();
    let mut ranges: Option<String> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| multipart_error(err.to_string()))?
    {
        match field.name() {
            Some("file") => {
                filename = field.file_name().unwrap_or("upload.pdf").to_string();
                let bytes = field
                    .bytes()
                    .await
                    .map_err(|err| multipart_error(err.to_string()))?;
                file_bytes = Some(bytes.to_vec());
            }
            Some("ranges") => {
                let text = field
                    .text()
                    .await
                    .map_err(|err| multipart_error(err.to_string()))?;
                ranges = Some(text.trim().to_string());
            }
            _ => {}
        }
    }

    let file_bytes = file_bytes.ok_or_else(|| {
        AppError::custom(
            StatusCode::BAD_REQUEST,
            "FILE_REQUIRED",
            "Multipart field `file` is required",
        )
    })?;
    let ranges = ranges.filter(|r| !r.is_empty()).ok_or_else(|| {
        AppError::custom(
            StatusCode::BAD_REQUEST,
            "RANGES_REQUIRED",
            "Multipart field `ranges` is required (comma-separated 1-based page ranges)",
        )
    })?;

    Ok((file_bytes, filename, ranges))
}

fn multipart_error(message: String) -> AppError {
    AppError::custom(StatusCode::BAD_REQUEST, "MULTIPART_ERROR", message)
}

async fn read_uploaded_images(
    multipart: &mut Multipart,
) -> Result<(Vec<(Vec<u8>, String)>, Option<Vec<usize>>), AppError> {
    let mut files: Vec<(Vec<u8>, String)> = Vec::new();
    let mut order: Option<Vec<usize>> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| multipart_error(err.to_string()))?
    {
        let name = field.name().unwrap_or("").to_string();

        if name == "file" {
            let filename = field.file_name().unwrap_or("image.jpg").to_string();
            let bytes = field
                .bytes()
                .await
                .map_err(|err| multipart_error(err.to_string()))?;
            files.push((bytes.to_vec(), filename));
        } else if name == "order" {
            let text = field
                .text()
                .await
                .map_err(|err| multipart_error(err.to_string()))?;
            let parsed: Result<Vec<usize>, _> =
                text.split(',').map(|s| s.trim().parse::<usize>()).collect();
            order = Some(parsed.map_err(|_| {
                AppError::custom(
                    StatusCode::BAD_REQUEST,
                    "INVALID_ORDER",
                    "Order must be comma-separated indices (e.g., \"0,2,1\")",
                )
            })?);
        }
    }

    if files.is_empty() {
        return Err(AppError::custom(
            StatusCode::BAD_REQUEST,
            "FILE_REQUIRED",
            "At least one multipart field `file` is required",
        ));
    }

    Ok((files, order))
}

async fn read_uploaded_pdfs(
    multipart: &mut Multipart,
) -> Result<(Vec<(Vec<u8>, String)>, Option<Vec<usize>>), AppError> {
    let mut files: Vec<(Vec<u8>, String)> = Vec::new();
    let mut order: Option<Vec<usize>> = None;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|err| multipart_error(err.to_string()))?
    {
        let name = field.name().unwrap_or("").to_string();

        if name == "file" {
            let filename = field.file_name().unwrap_or("upload.pdf").to_string();
            let bytes = field
                .bytes()
                .await
                .map_err(|err| multipart_error(err.to_string()))?;
            files.push((bytes.to_vec(), filename));
        } else if name == "order" {
            let text = field
                .text()
                .await
                .map_err(|err| multipart_error(err.to_string()))?;
            let parsed: Result<Vec<usize>, _> =
                text.split(',').map(|s| s.trim().parse::<usize>()).collect();
            order = Some(parsed.map_err(|_| {
                AppError::custom(
                    StatusCode::BAD_REQUEST,
                    "INVALID_ORDER",
                    "Order must be comma-separated indices (e.g., \"0,2,1\")",
                )
            })?);
        }
    }

    if files.is_empty() {
        return Err(AppError::custom(
            StatusCode::BAD_REQUEST,
            "FILE_REQUIRED",
            "At least one multipart field `file` is required",
        ));
    }

    Ok((files, order))
}
