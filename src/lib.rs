pub mod application;
pub mod config;
pub mod domain;
pub mod infrastructure;
pub mod presentation;

use std::sync::Arc;

use axum::Router;
use config::env::Config;
use std::net::SocketAddr;

use self::application::activity_log::ActivityLogService;
use self::application::auth::AuthService;
use self::application::conversion::{ConversionService, Converters, FileValidators};
use self::application::file_cleanup::FileCleanupTask;
use self::application::job_events::JobEventBroadcaster;
use self::application::job_queue_worker::JobQueueWorker;
use self::application::jwt::JwtService;
use self::application::login_attempt::LoginAttemptService;
use self::domain::pdf_to_image_converter::PdfToImageConverter;
use self::domain::storage::StorageRepository;
use self::infrastructure::activity_log_repository::PgActivityLogRepository;
use self::infrastructure::conversion_job_repository::PgConversionJobRepository;
use self::infrastructure::excel_validator::SimpleExcelValidator;
use self::infrastructure::ghostscript_client::GhostscriptPdfCompressor;
use self::infrastructure::image_to_pdf_converter::LopImageToPdfConverter;
use self::infrastructure::image_validator::SimpleImageValidator;
use self::infrastructure::local_storage_repository::LocalStorageRepository;
use self::infrastructure::login_attempt_repository::PgLoginAttemptRepository;
use self::infrastructure::lopdf_pdf_merger::LopdfPdfMerger;
use self::infrastructure::lopdf_pdf_splitter::LopdfPdfSplitter;
use self::infrastructure::lopdf_pdf_text_extractor::LopdfPdfTextExtractor;
use self::infrastructure::pdf_to_image_converter::PopplerPdfToImageConverter;
use self::infrastructure::pdf_validator::LopPdfValidator;
use self::infrastructure::ppt_validator::SimplePptValidator;
use self::infrastructure::s3_storage_repository::S3StorageRepository;
use self::infrastructure::unoserver_client::UnoserverClient;
use self::infrastructure::user_repository::PgUserRepository;
use self::infrastructure::word_validator::SimpleWordValidator;
use self::presentation::state::AppState;

pub fn build_router(max_upload_bytes: usize) -> Router<AppState> {
    presentation::router::create_router(max_upload_bytes)
}

pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    let config = Config::from_env()?;
    let pool = sqlx::PgPool::connect(&config.database_url).await?;

    // --- Storage backend wiring (ADR-0005) ---
    // "local" (dev) atau "s3" (prod, RustFS/MinIO/AWS). Consumer (handler, worker,
    // cleanup task) semuanya lewat trait StorageRepository, jadi ganti backend = ganti wiring ini.
    let storage: Arc<dyn StorageRepository> = match config.storage_backend.as_str() {
        "s3" => {
            log::info!(
                "Using S3 storage: endpoint={}, bucket={}",
                config.s3_endpoint,
                config.s3_bucket
            );
            let s3 = S3StorageRepository::new(
                &config.s3_endpoint,
                &config.s3_region,
                &config.s3_access_key_id,
                &config.s3_secret_access_key,
                &config.s3_bucket,
                config.s3_public_url.as_deref(),
                config.max_upload_size_mb,
                config.s3_presign_ttl_secs,
            )
            .await
            .map_err(|e| format!("S3 init error: {e:?}"))?;
            Arc::new(s3)
        }
        _ => {
            log::info!("Using local storage: base={}", config.storage_base_path);
            Arc::new(LocalStorageRepository::new(
                config.storage_base_path.clone(),
                config.max_upload_size_mb,
            ))
        }
    };

    storage
        .ensure_layout()
        .await
        .map_err(|e| format!("Storage init error: {:?}", e))?;

    let user_repo = Arc::new(PgUserRepository::new(pool.clone()));
    let jwt_service = Arc::new(JwtService::new(
        config.jwt_secret.clone(),
        config.jwt_expires_in as i64,
    ));
    let login_attempt_service = Arc::new(LoginAttemptService::new(Arc::new(
        PgLoginAttemptRepository::new(pool.clone()),
    )));
    let auth_service = Arc::new(AuthService::new(
        user_repo,
        login_attempt_service,
        jwt_service.clone(),
    ));
    let activity_log_repo = Arc::new(PgActivityLogRepository::new(pool.clone()));
    let pdf_to_image_converter: Arc<dyn PdfToImageConverter> =
        Arc::new(PopplerPdfToImageConverter::new(150));
    let pdf_to_image_for_worker = Arc::clone(&pdf_to_image_converter);
    let storage_for_worker = Arc::clone(&storage);
    let storage_for_state = Arc::clone(&storage);
    let validators = FileValidators {
        pdf: Arc::new(LopPdfValidator::new(config.max_upload_size_mb)),
        word: Arc::new(SimpleWordValidator::new(config.max_upload_size_mb)),
        image: Arc::new(SimpleImageValidator::new(config.max_upload_size_mb)),
        excel: Arc::new(SimpleExcelValidator::new(config.max_upload_size_mb)),
        ppt: Arc::new(SimplePptValidator::new(config.max_upload_size_mb)),
    };
    let converters = Converters {
        uno: Arc::new(UnoserverClient::new(
            config.uno_server_host,
            config.uno_server_port,
            config.uno_server_timeout_secs,
        )),
        image_to_pdf: Arc::new(LopImageToPdfConverter::new()),
        pdf_to_image: pdf_to_image_converter,
        pdf_compressor: Arc::new(GhostscriptPdfCompressor::new(
            config.gs_binary_path,
            config.gs_timeout_secs,
        )),
        pdf_merger: Arc::new(LopdfPdfMerger::new()),
        pdf_text_extractor: Arc::new(LopdfPdfTextExtractor::new()),
        pdf_splitter: Arc::new(LopdfPdfSplitter::new()),
    };
    let validators = Arc::new(validators);
    let converters = Arc::new(converters);
    let conversion_service = Arc::new(ConversionService::new(
        Arc::new(PgConversionJobRepository::new(pool.clone())),
        activity_log_repo.clone(),
        Arc::clone(&storage),
        (*validators).clone(),
        (*converters).clone(),
        config.storage_base_path.clone().into(),
    ));
    let activity_log_service = Arc::new(ActivityLogService::new(activity_log_repo));

    let job_event_broadcaster = Arc::new(JobEventBroadcaster::default());

    // Reclaim stale 'processing' jobs di startup (worker crash / restart).
    let stale_threshold = std::time::Duration::from_secs(config.worker_stale_job_threshold_secs);
    reclaim_stale_jobs(&pool, stale_threshold).await?;

    // Spawn worker(s) di background.
    let worker_concurrency = config.worker_concurrency.max(1);
    for _ in 0..worker_concurrency {
        let worker = JobQueueWorker::new(
            Arc::new(PgConversionJobRepository::new(pool.clone())),
            Arc::clone(&storage_for_worker),
            Arc::clone(&job_event_broadcaster),
            (*validators).clone(),
            (*converters).clone(),
            config.storage_base_path.clone().into(),
            std::time::Duration::from_millis(config.worker_poll_interval_ms),
        );
        tokio::spawn(worker.run());
    }
    drop(pdf_to_image_for_worker);

    // Periodic stale-job reclamation (tiap 60s, threshold 120s).
    {
        let pool = pool.clone();
        tokio::spawn(async move {
            let mut ticker = tokio::time::interval(std::time::Duration::from_secs(60));
            ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
            loop {
                ticker.tick().await;
                if let Err(e) = reclaim_stale_jobs(&pool, stale_threshold).await {
                    log::error!("Periodic stale-job reclamation failed: {}", e);
                }
            }
        });
    }

    // --- File Cleanup background task (ADR-0004) ---
    // Hapus file job terminal > file_ttl (default 24h) dan draft stale > draft_ttl (default 1h).
    let cleanup_task = FileCleanupTask::new(
        pool.clone(),
        Arc::clone(&storage),
        config.file_ttl_hours,
        config.draft_ttl_hours,
        config.cleanup_interval_secs,
    );
    tokio::spawn(cleanup_task.run());

    let state = AppState {
        auth_service,
        jwt_service,
        conversion_service,
        activity_log_service,
        job_event_broadcaster,
        storage: storage_for_state,
    };

    let app = build_router((config.max_upload_size_mb as usize) * 1024 * 1024).with_state(state);
    let addr = format!("0.0.0.0:{}", config.port);
    let listener = tokio::net::TcpListener::bind(&addr).await?;

    log::info!("Listening on {}", addr);

    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<SocketAddr>(),
    )
    .await?;

    Ok(())
}

/// Reset job `processing` yang stale (lebih dari `threshold`) kembali ke `queued`.
/// Dipanggil di startup dan periodik untuk menutup lubang job stuck saat restart/crash.
async fn reclaim_stale_jobs(
    pool: &sqlx::PgPool,
    threshold: std::time::Duration,
) -> Result<(), sqlx::Error> {
    let affected = sqlx::query!(
        r#"
        UPDATE conversion_jobs
        SET status = 'queued', updated_at = NOW()
        WHERE status = 'processing'
          AND updated_at < NOW() - ($1 || ' seconds')::interval
        "#,
        threshold.as_secs().to_string(),
    )
    .execute(pool)
    .await?
    .rows_affected();

    if affected > 0 {
        log::info!("Reclaimed {} stale processing job(s)", affected);
    }
    Ok(())
}
