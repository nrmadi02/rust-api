use async_trait::async_trait;
use sqlx::PgPool;
use uuid::Uuid;

use crate::domain::conversion_job::{ConversionJob, ConversionJobRepository, JobStatus, JobType};

type DynError = Box<dyn std::error::Error + Send + Sync>;

pub struct PgConversionJobRepository {
    pool: PgPool,
}

impl PgConversionJobRepository {
    pub fn new(pool: PgPool) -> Self {
        Self { pool }
    }
}

#[async_trait]
impl ConversionJobRepository for PgConversionJobRepository {
    async fn create_job(&self, job: &ConversionJob) -> Result<ConversionJob, DynError> {
        let row = sqlx::query_as!(
            ConversionJob,
            r#"
            INSERT INTO conversion_jobs (
                id,
                user_id,
                job_type,
                status,
                input_file,
                output_file,
                error_message,
                metadata
            )
            VALUES ($1, $2, $3, $4, $5, $6, $7, $8)
            RETURNING
                id,
                user_id,
                job_type as "job_type: JobType",
                status as "status: JobStatus",
                input_file,
                output_file,
                error_message,
                duration_ms,
                metadata,
                created_at,
                updated_at
            "#,
            job.id,
            job.user_id,
            job.job_type as JobType,
            job.status as JobStatus,
            job.input_file,
            job.output_file,
            job.error_message,
            job.metadata,
        )
        .fetch_one(&self.pool)
        .await?;

        Ok(row)
    }

    async fn find_by_id(&self, id: Uuid) -> Result<Option<ConversionJob>, DynError> {
        let row = sqlx::query_as!(
            ConversionJob,
            r#"
            SELECT
                id,
                user_id,
                job_type as "job_type: JobType",
                status as "status: JobStatus",
                input_file,
                output_file,
                error_message,
                duration_ms,
                metadata,
                created_at,
                updated_at
            FROM conversion_jobs
            WHERE id = $1
            "#,
            id
        )
        .fetch_optional(&self.pool)
        .await?;

        Ok(row)
    }

    async fn find_by_user(
        &self,
        user_id: Uuid,
        page: u32,
        per_page: u32,
        status: Option<JobStatus>,
    ) -> Result<(Vec<ConversionJob>, u64), DynError> {
        let offset = (page.saturating_sub(1)) * per_page;
        let status_filter = status.map(|s| s.as_str());

        let items = sqlx::query_as!(
            ConversionJob,
            r#"
            SELECT
                id,
                user_id,
                job_type as "job_type: JobType",
                status as "status: JobStatus",
                input_file,
                output_file,
                error_message,
                duration_ms,
                metadata,
                created_at,
                updated_at
            FROM conversion_jobs
            WHERE user_id = $1
              AND ($2::text IS NULL OR status = $2)
            ORDER BY created_at DESC
            LIMIT $3 OFFSET $4
            "#,
            user_id,
            status_filter,
            per_page as i64,
            offset as i64,
        )
        .fetch_all(&self.pool)
        .await?;

        let total: i64 = sqlx::query_scalar!(
            r#"
            SELECT COUNT(*) as "count!"
            FROM conversion_jobs
            WHERE user_id = $1
              AND ($2::text IS NULL OR status = $2)
            "#,
            user_id,
            status_filter,
        )
        .fetch_one(&self.pool)
        .await?;

        Ok((items, total as u64))
    }

    async fn update_status(
        &self,
        id: Uuid,
        status: JobStatus,
        output_file: Option<&str>,
        error_message: Option<&str>,
        duration_ms: Option<i32>,
    ) -> Result<ConversionJob, DynError> {
        let row = sqlx::query_as!(
            ConversionJob,
            r#"
            UPDATE conversion_jobs
            SET status = $2,
                output_file = $3,
                error_message = $4,
                duration_ms = COALESCE($5, duration_ms),
                updated_at = NOW()
            WHERE id = $1
            RETURNING
                id,
                user_id,
                job_type as "job_type: JobType",
                status as "status: JobStatus",
                input_file,
                output_file,
                error_message,
                duration_ms,
                metadata,
                created_at,
                updated_at
            "#,
            id,
            status as JobStatus,
            output_file,
            error_message,
            duration_ms,
        )
        .fetch_optional(&self.pool)
        .await?
        .ok_or("Job not found")?;

        Ok(row)
    }

    async fn delete_draft(&self, id: Uuid) -> Result<(), DynError> {
        let result = sqlx::query!(
            r#"
            DELETE FROM conversion_jobs
            WHERE id = $1
                AND status = 'draft'
            "#,
            id,
        )
        .execute(&self.pool)
        .await?;

        if result.rows_affected() == 0 {
            return Err("Job not found or not in Draft status".into());
        }

        Ok(())
    }

    async fn claim_next_queued(&self) -> Result<Option<ConversionJob>, DynError> {
        let mut tx = self.pool.begin().await?;

        let row = sqlx::query_as!(
            ConversionJob,
            r#"
            SELECT
                id,
                user_id,
                job_type as "job_type: JobType",
                status as "status: JobStatus",
                input_file,
                output_file,
                error_message,
                duration_ms,
                metadata,
                created_at,
                updated_at
            FROM conversion_jobs
            WHERE status = 'queued'
            ORDER BY created_at
            FOR UPDATE SKIP LOCKED
            LIMIT 1
            "#,
        )
        .fetch_optional(&mut *tx)
        .await?;

        let Some(job) = row else {
            tx.commit().await?;
            return Ok(None);
        };

        sqlx::query!(
            r#"
            UPDATE conversion_jobs
            SET status = 'processing', updated_at = NOW()
            WHERE id = $1
            "#,
            job.id,
        )
        .execute(&mut *tx)
        .await?;

        // Re-fetch dalam transaksi yang sama sehingga status `processing` ikut terekam.
        let claimed = sqlx::query_as!(
            ConversionJob,
            r#"
            SELECT
                id,
                user_id,
                job_type as "job_type: JobType",
                status as "status: JobStatus",
                input_file,
                output_file,
                error_message,
                duration_ms,
                metadata,
                created_at,
                updated_at
            FROM conversion_jobs
            WHERE id = $1
            "#,
            job.id,
        )
        .fetch_one(&mut *tx)
        .await?;

        tx.commit().await?;

        Ok(Some(claimed))
    }
}
