use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use tokio::time::sleep;
use uuid::Uuid;

use crate::application::conversion::{Converters, FileValidators};
use crate::application::job_events::{JobEventBroadcaster, JobStatusEvent};
use crate::domain::conversion_job::{ConversionJob, ConversionJobRepository, JobStatus, JobType};
use crate::domain::storage::StorageRepository;
use crate::infrastructure::ghostscript_client::CompressError;

/// Nama key metadata untuk level kompresi.
pub const METADATA_COMPRESS_LEVEL: &str = "level";
/// Nama key metadata untuk order merge.
pub const METADATA_MERGE_ORDER: &str = "order";
/// Nama key metadata untuk spec ranges split.
pub const METADATA_SPLIT_RANGES: &str = "ranges";

/// Grace period sebelum channel broadcast job terminal di-cleanup.
/// Memberi waktu client reconnect / drain event `done`/`failed`.
pub const BROADCAST_CLEANUP_GRACE_SECS: u64 = 60;

/// Worker background yang mempoll antrian `conversion_jobs` via SKIP LOCKED,
/// menjalankan konversi, dan broadcast event status lewat `JobEventBroadcaster`.
#[derive(Clone)]
pub struct JobQueueWorker {
    job_repo: Arc<dyn ConversionJobRepository>,
    storage: Arc<dyn StorageRepository>,
    broadcaster: Arc<JobEventBroadcaster>,
    converters: Converters,
    storage_base_path: PathBuf,
    poll_interval: Duration,
}

impl JobQueueWorker {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        job_repo: Arc<dyn ConversionJobRepository>,
        storage: Arc<dyn StorageRepository>,
        broadcaster: Arc<JobEventBroadcaster>,
        _validators: FileValidators,
        converters: Converters,
        storage_base_path: PathBuf,
        poll_interval: Duration,
    ) -> Self {
        Self {
            job_repo,
            storage,
            broadcaster,
            converters,
            storage_base_path,
            poll_interval,
        }
    }

    /// Jalankan worker loop selamanya. Panggil dengan `tokio::spawn` di startup.
    pub async fn run(self) {
        log::info!(
            "JobQueueWorker started, poll_interval={:?}",
            self.poll_interval
        );
        loop {
            match self.job_repo.claim_next_queued().await {
                Ok(Some(job)) => {
                    let worker = self.clone();
                    // Bungkus process_job agar panic satu job tidak mematikan loop.
                    if let Err(panic) = tokio::task::spawn(async move {
                        worker.process_job(job).await;
                    })
                    .await
                    {
                        log::error!("JobQueueWorker job panicked: {}", panic);
                    }
                }
                Ok(None) => {
                    sleep(self.poll_interval).await;
                }
                Err(e) => {
                    log::error!("JobQueueWorker claim error: {}. Retrying in 1s.", e);
                    sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }

    async fn process_job(&self, job: ConversionJob) {
        let start = Instant::now();
        let job_id = job.id;

        // Broadcast status processing (job sudah di-set processing oleh claim).
        self.broadcast_status(&job).await;

        let result = self.execute_conversion(&job).await;

        match result {
            Ok(output_relative) => {
                let duration_ms = start.elapsed().as_millis() as i32;
                if let Err(e) = self
                    .job_repo
                    .update_status(
                        job.id,
                        JobStatus::Done,
                        Some(&output_relative),
                        None,
                        Some(duration_ms),
                    )
                    .await
                {
                    log::error!("Failed to mark job {} done: {}", job.id, e);
                }
                let mut done_job = job.clone();
                done_job.status = JobStatus::Done;
                done_job.output_file = Some(output_relative);
                done_job.duration_ms = Some(duration_ms);
                self.broadcast_status(&done_job).await;
            }
            Err(err) => {
                let duration_ms = start.elapsed().as_millis() as i32;
                let msg = err.to_string();
                if let Err(e) = self
                    .job_repo
                    .update_status(
                        job.id,
                        JobStatus::Failed,
                        None,
                        Some(&msg),
                        Some(duration_ms),
                    )
                    .await
                {
                    log::error!("Failed to mark job {} failed: {}", job.id, e);
                }
                let mut failed_job = job;
                failed_job.status = JobStatus::Failed;
                failed_job.error_message = Some(msg);
                failed_job.duration_ms = Some(duration_ms);
                self.broadcast_status(&failed_job).await;
            }
        }

        // Schedule channel cleanup after grace period so reconnecting clients can
        // still drain the terminal event. Without this, HashMap entries accumulate.
        self.schedule_broadcast_cleanup(job_id);
    }

    fn schedule_broadcast_cleanup(&self, job_id: Uuid) {
        let broadcaster = Arc::clone(&self.broadcaster);
        tokio::spawn(async move {
            sleep(Duration::from_secs(BROADCAST_CLEANUP_GRACE_SECS)).await;
            broadcaster.cleanup(job_id).await;
        });
    }

    async fn broadcast_status(&self, job: &ConversionJob) {
        let event = JobStatusEvent::from_job(job);
        self.broadcaster.broadcast(&event).await;
    }

    /// Dispatch konversi berdasarkan job_type. Menyatukan semua logic yang dulu
    /// terpencar di `ConversionWorker` (async jobs) dan `conversion.rs` (sync tools).
    async fn execute_conversion(
        &self,
        job: &ConversionJob,
    ) -> Result<String, Box<dyn std::error::Error + Send + Sync>> {
        let output_relative = self.storage.output_relative_path(job.id, job.job_type);
        let output_path = self.storage_base_path.join(&output_relative);

        match job.job_type {
            JobType::PdfToWord
            | JobType::WordToPdf
            | JobType::PdfToExcel
            | JobType::ExcelToPdf
            | JobType::PptToPdf
            | JobType::PdfToPpt => {
                let input_path = self.storage_base_path.join(&job.input_file);
                self.converters
                    .uno
                    .convert(&input_path, &output_path, &job.job_type)
                    .await?;
            }
            JobType::ImageToPdf => {
                let image_dir = self.storage_base_path.join(&job.input_file);
                self.convert_images(&image_dir, &output_path)?;
            }
            JobType::PdfToImage => {
                let input_path = self.storage_base_path.join(&job.input_file);
                self.convert_pdf_to_images(&input_path, job.id, &output_path)?;
            }
            JobType::CompressPdf => {
                self.run_compress(job, &output_path).await?;
            }
            JobType::MergePdf => {
                self.run_merge(job, &output_path).await?;
            }
            JobType::ExtractPdfText => {
                self.run_extract_text(job, &output_path).await?;
            }
            JobType::SplitPdf => {
                self.run_split(job, &output_path).await?;
            }
        }

        Ok(output_relative)
    }

    fn convert_images(
        &self,
        image_dir: &Path,
        output: &Path,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let mut entries: Vec<_> = std::fs::read_dir(image_dir)?
            .filter_map(|e| e.ok())
            .filter(|e| {
                e.path()
                    .extension()
                    .is_some_and(|ext| matches!(ext.to_str(), Some("jpg" | "jpeg" | "png")))
            })
            .collect();
        entries.sort_by_key(|e| e.file_name());

        let paths: Vec<_> = entries.iter().map(|e| e.path()).collect();
        let refs: Vec<_> = paths.iter().map(|p| p.as_path()).collect();

        let converter = self.converters.image_to_pdf.clone();
        let output = output.to_path_buf();
        tokio::task::block_in_place(|| converter.convert(&refs, &output))
    }

    fn convert_pdf_to_images(
        &self,
        input: &Path,
        job_id: Uuid,
        output_zip: &Path,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let converter = self.converters.pdf_to_image.clone();
        let render_dir = output_zip
            .parent()
            .unwrap_or(Path::new("."))
            .join("render_tmp");
        let render_dir_clone = render_dir.clone();

        let images = tokio::task::block_in_place(|| converter.convert(input, &render_dir_clone))?;

        let pages: Vec<(u32, Vec<u8>)> = images
            .iter()
            .enumerate()
            .map(|(i, path)| {
                let data = std::fs::read(path)?;
                Ok::<(u32, Vec<u8>), std::io::Error>(((i + 1) as u32, data))
            })
            .collect::<Result<_, _>>()?;

        let storage = self.storage.clone();
        let pages_ref: Vec<(u32, Vec<u8>)> = pages.clone();
        tokio::task::block_in_place(|| {
            let rt = tokio::runtime::Handle::current();
            rt.block_on(storage.save_page_images(job_id, &pages_ref))
                .map_err(|e| format!("{:?}", e))
        })?;

        let zip_bytes = Self::create_zip(&pages)?;

        if let Some(parent) = output_zip.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(output_zip, &zip_bytes)?;

        std::fs::remove_dir_all(&render_dir).ok();

        Ok(())
    }

    fn create_zip(
        pages: &[(u32, Vec<u8>)],
    ) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
        use std::io::Write;

        let mut buf = std::io::Cursor::new(Vec::new());
        let mut zip_writer = zip::ZipWriter::new(&mut buf);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated);

        for (page_num, data) in pages {
            let name = format!("page_{:03}.png", page_num);
            zip_writer.start_file(&name, options)?;
            zip_writer.write_all(data)?;
        }

        zip_writer.finish()?;
        Ok(buf.into_inner())
    }

    async fn run_compress(
        &self,
        job: &ConversionJob,
        output_path: &Path,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        use crate::domain::pdf_compressor::CompressionLevel;

        let input_path = self.storage_base_path.join(&job.input_file);
        let input = std::fs::read(&input_path)?;

        let level = job
            .metadata
            .as_ref()
            .and_then(|m| m.get(METADATA_COMPRESS_LEVEL))
            .and_then(|v| v.as_str())
            .and_then(|s| CompressionLevel::parse_level(s).ok())
            .unwrap_or(CompressionLevel::Medium);

        let compressed = self
            .converters
            .pdf_compressor
            .compress(&input, level)
            .await
            .map_err(|err| match err.downcast_ref::<CompressError>() {
                Some(CompressError::Unavailable) => {
                    Box::new(CompressError::Unavailable) as Box<dyn std::error::Error + Send + Sync>
                }
                Some(CompressError::Spawn(io_err))
                    if matches!(
                        io_err.kind(),
                        std::io::ErrorKind::NotFound | std::io::ErrorKind::PermissionDenied
                    ) =>
                {
                    Box::new(CompressError::Unavailable) as Box<dyn std::error::Error + Send + Sync>
                }
                _ => err,
            })?;

        if let Some(parent) = output_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(output_path, &compressed).await?;
        Ok(())
    }

    async fn run_merge(
        &self,
        job: &ConversionJob,
        output_path: &Path,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        // Files on disk are already stored in final merge order by create_merge_pdf_draft
        // (input_000 = first output page, ...). Do NOT re-apply metadata.order here —
        // that double-applies the permutation and scrambles the result.
        let inputs = self
            .storage
            .read_pdf_inputs(job.user_id, job.id)
            .await
            .map_err(|e| format!("failed to read merge inputs: {:?}", e))?;

        let merger = self.converters.pdf_merger.clone();
        let byte_slices = inputs;
        let merged = tokio::task::spawn_blocking(move || {
            let refs: Vec<&[u8]> = byte_slices.iter().map(|b| b.as_slice()).collect();
            merger.merge(&refs)
        })
        .await
        .map_err(|e| format!("merge task panicked: {}", e))?
        .map_err(|err| format!("failed to merge PDFs: {}", err))?;

        if let Some(parent) = output_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(output_path, &merged).await?;
        Ok(())
    }

    async fn run_extract_text(
        &self,
        job: &ConversionJob,
        output_path: &Path,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        let input_path = self.storage_base_path.join(&job.input_file);
        let input = std::fs::read(&input_path)?;

        let extractor = self.converters.pdf_text_extractor.clone();
        let extracted = tokio::task::spawn_blocking(move || extractor.extract(&input))
            .await
            .map_err(|e| format!("extract task panicked: {}", e))?
            .map_err(|err| format!("failed to extract text from PDF: {}", err))?;

        if let Some(parent) = output_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(output_path, extracted.text.as_bytes()).await?;
        Ok(())
    }

    async fn run_split(
        &self,
        job: &ConversionJob,
        output_path: &Path,
    ) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        use crate::domain::pdf_splitter::parse_page_ranges;

        let input_path = self.storage_base_path.join(&job.input_file);
        let input = std::fs::read(&input_path)?;

        let ranges_spec = job
            .metadata
            .as_ref()
            .and_then(|m| m.get(METADATA_SPLIT_RANGES))
            .and_then(|v| v.as_str())
            .ok_or("missing split ranges in job metadata")?;

        let ranges =
            parse_page_ranges(ranges_spec).map_err(|msg| format!("invalid ranges: {}", msg))?;

        let splitter = self.converters.pdf_splitter.clone();
        let ranges_clone = ranges.clone();
        let parts = tokio::task::spawn_blocking(move || splitter.split(&input, &ranges_clone))
            .await
            .map_err(|e| format!("split task panicked: {}", e))?
            .map_err(|err| format!("failed to split PDF: {}", err))?;

        let zip_bytes = crate::application::conversion::create_split_zip(&parts)
            .map_err(|e| format!("failed to pack split zip: {}", e))?;

        if let Some(parent) = output_path.parent() {
            tokio::fs::create_dir_all(parent).await?;
        }
        tokio::fs::write(output_path, &zip_bytes).await?;
        Ok(())
    }
}
