use crate::presentation::handlers::health;
use crate::presentation::openapi::ApiDoc;
use tower_governor::{
    GovernorLayer, governor::GovernorConfigBuilder, key_extractor::SmartIpKeyExtractor,
};

use axum::{
    Router,
    extract::DefaultBodyLimit,
    routing::{get, post},
};
use utoipa::OpenApi;
use utoipa_scalar::{Scalar, Servable};

use super::handlers::{activity_log, auth, conversion, job_events, profile};
use super::state::AppState;

/// Build the application router.
///
/// `max_upload_bytes` is the per-file upload cap (from `MAX_UPLOAD_SIZE_MB`). It is applied
/// as the global request body limit so oversized payloads are rejected during streaming
/// (413) instead of being fully buffered into RAM first — preventing memory-exhaustion DoS.
/// Multi-file endpoints (merge-pdf up to 50 files, image-to-pdf) get a multiplier (55×)
/// to accommodate the aggregate, while single-file endpoints are bounded by the base cap.
pub fn create_router(max_upload_bytes: usize) -> Router<AppState> {
    let login_governer_config = GovernorConfigBuilder::default()
        .per_second(2)
        .burst_size(5)
        .use_headers()
        .key_extractor(SmartIpKeyExtractor)
        .finish()
        .unwrap();

    let auth_routes = Router::new()
        .route("/api/auth/register", post(auth::register))
        .route("/api/auth/login", post(auth::login))
        .layer(GovernorLayer::new(login_governer_config));

    let public = Router::new()
        .route("/", get(health::health_check))
        .route(
            "/openapi.json",
            get(crate::presentation::openapi::openapi_json),
        )
        .merge(auth_routes);

    // Multi-file endpoints (merge-pdf ≤ 50 files, image-to-pdf ≤ many) need an aggregate
    // cap; single-file endpoints are bounded by the base cap via per-validator size checks.
    // 64 KiB of overhead per request covers multipart boundaries/headers.
    let single_file_limit = max_upload_bytes + 64 * 1024;
    let multi_file_limit = max_upload_bytes.saturating_mul(55) + 64 * 1024;

    // Routes that accept multiple files in one request.
    let multi_file_upload = Router::new()
        .route(
            "/api/v1/convert/image-to-pdf",
            post(conversion::upload_image_to_pdf),
        )
        .route(
            "/api/v1/tools/merge-pdf",
            post(conversion::upload_merge_pdf),
        )
        .layer(DefaultBodyLimit::max(multi_file_limit));

    let protected = Router::new()
        .route("/api/profile/me", get(profile::me))
        .route(
            "/api/v1/me/activity-logs",
            get(activity_log::list_activity_logs),
        )
        .route(
            "/api/v1/convert/pdf-to-word",
            post(conversion::upload_pdf_to_word),
        )
        .route(
            "/api/v1/convert/word-to-pdf",
            post(conversion::upload_word_to_pdf),
        )
        // image-to-pdf is registered in `multi_file_upload` (higher aggregate limit).
        .route(
            "/api/v1/convert/pdf-to-image",
            post(conversion::upload_pdf_to_image),
        )
        .route(
            "/api/v1/convert/excel-to-pdf",
            post(conversion::upload_excel_to_pdf),
        )
        .route(
            "/api/v1/convert/ppt-to-pdf",
            post(conversion::upload_ppt_to_pdf),
        )
        .route(
            "/api/v1/convert/pdf-to-excel",
            post(conversion::upload_pdf_to_excel),
        )
        .route(
            "/api/v1/convert/pdf-to-ppt",
            post(conversion::upload_pdf_to_ppt),
        )
        .route("/api/v1/convert/jobs", get(conversion::list_jobs))
        .route(
            "/api/v1/convert/jobs/{id}",
            get(conversion::get_job).delete(conversion::delete_job),
        )
        .route(
            "/api/v1/convert/jobs/{id}/download",
            get(conversion::download_job),
        )
        .route(
            "/api/v1/convert/jobs/{id}/pages/{page}",
            get(conversion::download_job_page),
        )
        .route(
            "/api/v1/convert/jobs/{id}/confirm",
            post(conversion::confirm_job),
        )
        .route(
            "/api/v1/convert/jobs/{id}/events",
            get(job_events::stream_job_events),
        )
        .route(
            "/api/v1/tools/compress-pdf",
            post(conversion::upload_compress_pdf),
        )
        // merge-pdf is registered in `multi_file_upload` (higher aggregate limit).
        .route(
            "/api/v1/tools/pdf-extract-text",
            post(conversion::upload_extract_pdf_text),
        )
        .route(
            "/api/v1/tools/split-pdf",
            post(conversion::upload_split_pdf),
        )
        .layer(DefaultBodyLimit::max(single_file_limit));

    let doc = Scalar::with_url("/scalar", ApiDoc::openapi());

    Router::new()
        .merge(public)
        .merge(protected)
        .merge(multi_file_upload)
        .merge(doc)
}
