use std::sync::Arc;
use std::time::Duration;

use sqlx::PgPool;
use uuid::Uuid;

use crate::domain::storage::StorageRepository;

/// Background task yang menghapus file job lama secara periodik (ADR-0004).
///
/// Dua kategori file yang di-cleanup:
/// 1. **Job terminal lama** — `status IN ('done','failed')` dan `updated_at` lebih lama
///    dari `file_ttl` (default 24 jam). File sudah tidak dibutuhkan setelah download.
/// 2. **Draft stale** — `status = 'draft'` dan `updated_at` lebih lama dari `draft_ttl`
///    (default 1 jam). User upload tapi tidak pernah confirm.
///
/// Untuk setiap job: hapus file storage (best-effort) lalu hapus row DB. Errors ditangani
/// per-file dan tidak membatalkan iterasi berikutnya.
pub struct FileCleanupTask {
    pool: PgPool,
    storage: Arc<dyn StorageRepository>,
    file_ttl: Duration,
    draft_ttl: Duration,
    interval: Duration,
}

impl FileCleanupTask {
    pub fn new(
        pool: PgPool,
        storage: Arc<dyn StorageRepository>,
        file_ttl_hours: u64,
        draft_ttl_hours: u64,
        interval_secs: u64,
    ) -> Self {
        Self {
            pool,
            storage,
            file_ttl: Duration::from_secs(file_ttl_hours * 3600),
            draft_ttl: Duration::from_secs(draft_ttl_hours * 3600),
            interval: Duration::from_secs(interval_secs),
        }
    }

    /// Run loop selamanya. Dipanggil dengan `tokio::spawn` di startup.
    pub async fn run(self) {
        log::info!(
            "FileCleanupTask started, interval={:?}, file_ttl={:?}, draft_ttl={:?}",
            self.interval,
            self.file_ttl,
            self.draft_ttl
        );
        let mut ticker = tokio::time::interval(self.interval);
        ticker.set_missed_tick_behavior(tokio::time::MissedTickBehavior::Delay);
        loop {
            ticker.tick().await;
            if let Err(e) = self.run_once().await {
                log::error!("FileCleanupTask run failed: {}. Will retry next tick.", e);
            }
        }
    }

    async fn run_once(&self) -> Result<(), sqlx::Error> {
        let file_hours = self.file_ttl.as_secs() / 3600;
        let draft_hours = self.draft_ttl.as_secs() / 3600;

        // 1. Job terminal yang sudah lama (done/failed, updated_at < NOW - file_ttl).
        let old_jobs: Vec<(Uuid, Uuid)> = sqlx::query_as(
            r#"SELECT id, user_id FROM conversion_jobs
               WHERE status IN ('done','failed')
                 AND updated_at < NOW() - ($1 || ' hours')::interval"#,
        )
        .bind(file_hours.to_string())
        .fetch_all(&self.pool)
        .await?;

        // 2. Draft stale (status='draft', updated_at < NOW - draft_ttl).
        let stale_drafts: Vec<(Uuid, Uuid)> = sqlx::query_as(
            r#"SELECT id, user_id FROM conversion_jobs
               WHERE status = 'draft'
                 AND updated_at < NOW() - ($1 || ' hours')::interval"#,
        )
        .bind(draft_hours.to_string())
        .fetch_all(&self.pool)
        .await?;

        let mut deleted_files = 0u64;
        let mut deleted_rows = 0u64;

        for (job_id, user_id) in old_jobs.iter().chain(stale_drafts.iter()) {
            // Hapus file storage dulu (best-effort). Kalau gagal, tetap hapus row DB
            // (file orphan lebih baik daripada row nyangkut).
            if let Err(e) = self.storage.delete_job_files(*user_id, *job_id).await {
                log::warn!(
                    "Cleanup: failed to delete files for job {}: {:?}",
                    job_id,
                    e
                );
            } else {
                deleted_files += 1;
            }
            // Hapus row DB.
            match sqlx::query("DELETE FROM conversion_jobs WHERE id = $1")
                .bind(job_id)
                .execute(&self.pool)
                .await
            {
                Ok(r) => deleted_rows += r.rows_affected(),
                Err(e) => log::warn!("Cleanup: failed to delete row for job {}: {}", job_id, e),
            }
        }

        log::info!(
            "FileCleanupTask: {} old jobs, {} stale drafts processed. files_deleted={}, rows_deleted={}",
            old_jobs.len(),
            stale_drafts.len(),
            deleted_files,
            deleted_rows
        );
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn test_new_durations_correct() {
        let task = FileCleanupTask::new(pool_unused(), storage_unused(), 24, 1, 3600);
        assert_eq!(task.file_ttl, Duration::from_secs(24 * 3600));
        assert_eq!(task.file_ttl, Duration::from_secs(86_400));
        assert_eq!(task.draft_ttl, Duration::from_secs(1 * 3600));
        assert_eq!(task.draft_ttl, Duration::from_secs(3_600));
        assert_eq!(task.interval, Duration::from_secs(3_600));

        // Nilai nol juga menghasilkan durasi nol (tidak panic).
        let zero = FileCleanupTask::new(pool_unused(), storage_unused(), 0, 0, 0);
        assert_eq!(zero.file_ttl, Duration::from_secs(0));
        assert_eq!(zero.draft_ttl, Duration::from_secs(0));
        assert_eq!(zero.interval, Duration::from_secs(0));
    }

    /// Helper dummy pool untuk test logika murni (tidak pernah dipakai query).
    fn pool_unused() -> PgPool {
        // PgPool::connect_lazy tidak dialokasi sampai query pertama; aman untuk test
        // konstruksi durasi yang tidak menyentuh pool.
        PgPool::connect_lazy("postgres://unused").expect("lazy pool")
    }

    /// Helper dummy storage (tidak pernah dipakai karena test murni konstruksi).
    fn storage_unused() -> Arc<dyn StorageRepository> {
        struct Noop;
        #[async_trait::async_trait]
        impl StorageRepository for Noop {
            fn input_relative_path(&self, user_id: Uuid, job_id: Uuid, extension: &str) -> String {
                format!("uploads/{}/{}/input.{}", user_id, job_id, extension)
            }
            fn output_relative_path(
                &self,
                job_id: Uuid,
                _job_type: crate::domain::conversion_job::JobType,
            ) -> String {
                format!("outputs/{}/output", job_id)
            }
            fn image_dir_relative_path(&self, user_id: Uuid, job_id: Uuid) -> String {
                format!("uploads/{}/{}/images", user_id, job_id)
            }
            fn pdf_dir_relative_path(&self, user_id: Uuid, job_id: Uuid) -> String {
                format!("uploads/{}/{}/pdfs", user_id, job_id)
            }
            async fn ensure_layout(&self) -> crate::domain::storage::StorageResult<()> {
                Ok(())
            }
            async fn save_input(
                &self,
                _user_id: Uuid,
                _job_id: Uuid,
                _job_type: crate::domain::conversion_job::JobType,
                _extension: &str,
                _data: &[u8],
            ) -> crate::domain::storage::StorageResult<crate::domain::storage::StoredPaths>
            {
                unreachable!()
            }
            async fn save_image_input(
                &self,
                _user_id: Uuid,
                _job_id: Uuid,
                _index: usize,
                _extension: &str,
                _data: &[u8],
            ) -> crate::domain::storage::StorageResult<()> {
                unreachable!()
            }
            async fn save_pdf_input(
                &self,
                _user_id: Uuid,
                _job_id: Uuid,
                _index: usize,
                _data: &[u8],
            ) -> crate::domain::storage::StorageResult<()> {
                unreachable!()
            }
            async fn save_output(
                &self,
                _job_id: Uuid,
                _job_type: crate::domain::conversion_job::JobType,
                _data: &[u8],
            ) -> crate::domain::storage::StorageResult<std::path::PathBuf> {
                unreachable!()
            }
            async fn read_input(
                &self,
                _user_id: Uuid,
                _job_id: Uuid,
                _extension: &str,
            ) -> crate::domain::storage::StorageResult<Vec<u8>> {
                unreachable!()
            }
            async fn read_output(
                &self,
                _job_id: Uuid,
                _job_type: crate::domain::conversion_job::JobType,
            ) -> crate::domain::storage::StorageResult<Vec<u8>> {
                unreachable!()
            }
            async fn read_pdf_inputs(
                &self,
                _user_id: Uuid,
                _job_id: Uuid,
            ) -> crate::domain::storage::StorageResult<Vec<Vec<u8>>> {
                unreachable!()
            }
            async fn delete_job_files(
                &self,
                _user_id: Uuid,
                _job_id: Uuid,
            ) -> crate::domain::storage::StorageResult<()> {
                unreachable!()
            }
            async fn save_page_images(
                &self,
                _job_id: Uuid,
                _pages: &[(u32, Vec<u8>)],
            ) -> crate::domain::storage::StorageResult<()> {
                unreachable!()
            }
            async fn read_page_image(
                &self,
                _job_id: Uuid,
                _page: u32,
            ) -> crate::domain::storage::StorageResult<Vec<u8>> {
                unreachable!()
            }
            async fn presigned_download_url(
                &self,
                _key: &str,
                _ttl_secs: u64,
            ) -> crate::domain::storage::StorageResult<Option<String>> {
                unreachable!()
            }
        }
        Arc::new(Noop)
    }

    // -------------------------------------------------------------------------
    // DB-dependent tests. Dijalankan hanya dengan `--ignored` (butuh PostgreSQL
    // live via DATABASE_URL). Ikuti pola integration test lain.
    // -------------------------------------------------------------------------

    /// Bangun pool dari `DATABASE_URL`, atau `None` kalau env tidak diset /
    /// koneksi gagal. Ini normal agar `cargo test` tanpa DB tetap lulus.
    async fn test_pool() -> Option<(PgPool, Arc<dyn StorageRepository>)> {
        let database_url = std::env::var("DATABASE_URL").ok()?;
        let pool = PgPool::connect(&database_url).await.ok()?;
        let storage: Arc<dyn StorageRepository> = std::sync::Arc::new(
            crate::infrastructure::local_storage_repository::LocalStorageRepository::new(
                std::path::PathBuf::from("/tmp/file_cleanup_test_storage")
                    .join(Uuid::new_v4().to_string()),
                50,
            ),
        );
        Some((pool, storage))
    }

    async fn insert_job(pool: &PgPool, status: &str, hours_ago: i64) -> (Uuid, Uuid) {
        let user_id = Uuid::new_v4();
        let job_id = Uuid::new_v4();
        let age = format!("{} hours", hours_ago);
        sqlx::query(
            r#"INSERT INTO conversion_jobs
                 (id, user_id, job_type, status, input_path, updated_at, created_at)
               VALUES ($1, $2, 'pdf-to-word', $3, 'uploads/u/in.pdf',
                       NOW() - ($4 || ' hours')::interval, NOW())"#,
        )
        .bind(job_id)
        .bind(user_id)
        .bind(status)
        .bind(age)
        .execute(pool)
        .await
        .expect("insert job");
        (job_id, user_id)
    }

    async fn job_exists(pool: &PgPool, job_id: Uuid) -> bool {
        sqlx::query_scalar::<_, i64>("SELECT COUNT(*) FROM conversion_jobs WHERE id = $1")
            .bind(job_id)
            .fetch_one(pool)
            .await
            .expect("count jobs")
            > 0
    }

    #[tokio::test]
    #[ignore]
    async fn test_run_once_deletes_old_terminal_jobs() {
        let Some((pool, storage)) = test_pool().await else {
            eprintln!("Skipping: DATABASE_URL not set / unavailable");
            return;
        };
        let task = FileCleanupTask::new(pool.clone(), storage, 24, 1, 3600);
        let (job_id, _user_id) = insert_job(&pool, "done", 48).await;
        task.run_once().await.expect("run_once");
        assert!(
            !job_exists(&pool, job_id).await,
            "old job should be deleted"
        );
    }

    #[tokio::test]
    #[ignore]
    async fn test_run_once_keeps_recent_terminal_jobs() {
        let Some((pool, storage)) = test_pool().await else {
            eprintln!("Skipping: DATABASE_URL not set / unavailable");
            return;
        };
        let task = FileCleanupTask::new(pool.clone(), storage, 24, 1, 3600);
        let (job_id, _) = insert_job(&pool, "done", 1).await;
        task.run_once().await.expect("run_once");
        assert!(job_exists(&pool, job_id).await, "recent job should remain");
    }

    #[tokio::test]
    #[ignore]
    async fn test_run_once_deletes_stale_drafts() {
        let Some((pool, storage)) = test_pool().await else {
            eprintln!("Skipping: DATABASE_URL not set / unavailable");
            return;
        };
        let task = FileCleanupTask::new(pool.clone(), storage, 24, 1, 3600);
        let (job_id, _user_id) = insert_job(&pool, "draft", 5).await;
        task.run_once().await.expect("run_once");
        assert!(
            !job_exists(&pool, job_id).await,
            "stale draft should be deleted"
        );
    }

    #[tokio::test]
    #[ignore]
    async fn test_run_once_keeps_recent_drafts() {
        let Some((pool, storage)) = test_pool().await else {
            eprintln!("Skipping: DATABASE_URL not set / unavailable");
            return;
        };
        let task = FileCleanupTask::new(pool.clone(), storage, 24, 1, 3600);
        let (job_id, _) = insert_job(&pool, "draft", 0).await;
        task.run_once().await.expect("run_once");
        assert!(
            job_exists(&pool, job_id).await,
            "recent draft should remain"
        );
    }

    #[tokio::test]
    #[ignore]
    async fn test_run_once_skips_non_terminal() {
        let Some((pool, storage)) = test_pool().await else {
            eprintln!("Skipping: DATABASE_URL not set / unavailable");
            return;
        };
        let task = FileCleanupTask::new(pool.clone(), storage, 24, 1, 3600);
        let (queued_id, _) = insert_job(&pool, "queued", 100).await;
        let (processing_id, _) = insert_job(&pool, "processing", 100).await;
        task.run_once().await.expect("run_once");
        assert!(
            job_exists(&pool, queued_id).await,
            "queued job should not be deleted"
        );
        assert!(
            job_exists(&pool, processing_id).await,
            "processing job should not be deleted"
        );
    }
}
