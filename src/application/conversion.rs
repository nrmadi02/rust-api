use std::sync::Arc;

use uuid::Uuid;

use crate::application::error::ApplicationError;
use crate::domain::activity_log::{ActivityLog, ActivityLogRepository};
use crate::domain::conversion_job::{
    ConversionJob, ConversionJobRepository, JobStatus, JobType, UnoConverter,
};
use crate::domain::excel_validator::ExcelValidator;
use crate::domain::image_to_pdf_converter::ImageToPdfConverter;
use crate::domain::image_validator::ImageValidator;
use crate::domain::pdf_compressor::{CompressionLevel, PdfCompressor};
use crate::domain::pdf_merger::PdfMerger;
use crate::domain::pdf_splitter::{
    MAX_PAGE_RANGES, PdfSplitter, SplitPdfPart, parse_page_ranges,
    validate_ranges_against_page_count,
};
use crate::domain::pdf_text_extractor::PdfTextExtractor;
use crate::domain::pdf_to_image_converter::PdfToImageConverter;
use crate::domain::pdf_validator::PdfValidator;
use crate::domain::ppt_validator::PptValidator;
use crate::domain::storage::StorageRepository;
use crate::domain::word_validator::WordValidator;
use std::path::PathBuf;

use crate::application::job_queue_worker::{
    METADATA_COMPRESS_LEVEL, METADATA_MERGE_ORDER, METADATA_SPLIT_RANGES,
};

#[derive(Debug)]
pub struct UploadResult {
    pub job: ConversionJob,
}

#[derive(Debug)]
pub struct DraftResult {
    pub job: ConversionJob,
}

#[derive(Debug)]
pub struct DownloadConvertedFileResult {
    pub bytes: Vec<u8>,
    pub file_name: String,
    pub content_type: String,
}

/// Map a job type to the Content-Type of its converted output.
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

/// Map a job type to the Content-Type used when storing the S3 object.
pub fn storage_content_type_for(job_type: JobType) -> &'static str {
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
        JobType::ExtractPdfText => "text/plain",
        JobType::PdfToImage | JobType::SplitPdf => "application/zip",
        JobType::WordToPdf
        | JobType::ImageToPdf
        | JobType::CompressPdf
        | JobType::MergePdf
        | JobType::ExcelToPdf
        | JobType::PptToPdf => "application/pdf",
    }
}

#[derive(Clone)]
pub struct FileValidators {
    pub pdf: Arc<dyn PdfValidator>,
    pub word: Arc<dyn WordValidator>,
    pub image: Arc<dyn ImageValidator>,
    pub excel: Arc<dyn ExcelValidator>,
    pub ppt: Arc<dyn PptValidator>,
}

#[derive(Clone)]
pub struct Converters {
    pub uno: Arc<dyn UnoConverter>,
    pub image_to_pdf: Arc<dyn ImageToPdfConverter>,
    pub pdf_to_image: Arc<dyn PdfToImageConverter>,
    pub pdf_compressor: Arc<dyn PdfCompressor>,
    pub pdf_merger: Arc<dyn PdfMerger>,
    pub pdf_text_extractor: Arc<dyn PdfTextExtractor>,
    pub pdf_splitter: Arc<dyn PdfSplitter>,
}

pub struct ConversionService {
    job_repo: Arc<dyn ConversionJobRepository>,
    activity_log_repo: Arc<dyn ActivityLogRepository>,
    storage: Arc<dyn StorageRepository>,
    validators: FileValidators,
}

impl ConversionService {
    pub fn new(
        job_repo: Arc<dyn ConversionJobRepository>,
        activity_log_repo: Arc<dyn ActivityLogRepository>,
        storage: Arc<dyn StorageRepository>,
        validators: FileValidators,
        _converters: Converters,
        _storage_base_path: PathBuf,
    ) -> Self {
        Self {
            job_repo,
            activity_log_repo,
            storage,
            validators,
        }
    }

    pub async fn upload_pdf_to_word(
        &self,
        user_id: Uuid,
        file_bytes: &[u8],
        original_filename: &str,
    ) -> Result<UploadResult, ApplicationError> {
        let extension = original_filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_lowercase();
        if extension != "pdf" {
            return Err(ApplicationError::InvalidFile(
                "Only PDF files are accepted".into(),
            ));
        }
        let pdf_info = self.validators.pdf.validate(file_bytes)?;
        let job_id = Uuid::new_v4();
        let input_path = self
            .storage
            .input_relative_path(user_id, job_id, &extension);
        let job = ConversionJob::new_with_id(job_id, user_id, JobType::PdfToWord, input_path);
        self.storage
            .save_input(user_id, job_id, JobType::PdfToWord, &extension, file_bytes)
            .await?;
        let saved_job = self.job_repo.create_job(&job).await?;

        let activity = ActivityLog::upload_file(
            user_id,
            saved_job.id,
            original_filename,
            pdf_info.file_size_bytes as i64,
            pdf_info.page_count,
        );
        self.activity_log_repo.log_activity(&activity).await?;
        Ok(UploadResult { job: saved_job })
    }

    pub async fn upload_word_to_pdf(
        &self,
        user_id: Uuid,
        file_bytes: &[u8],
        original_filename: &str,
    ) -> Result<UploadResult, ApplicationError> {
        let extension = original_filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_lowercase();
        if !matches!(extension.as_str(), "doc" | "docx") {
            return Err(ApplicationError::InvalidFile(
                "Only DOC/DOCX files are accepted".into(),
            ));
        }
        let word_info = self.validators.word.validate(file_bytes, &extension)?;
        let job_id = Uuid::new_v4();
        let input_path = self
            .storage
            .input_relative_path(user_id, job_id, &extension);
        let job = ConversionJob::new_with_id(job_id, user_id, JobType::WordToPdf, input_path);
        self.storage
            .save_input(user_id, job_id, JobType::WordToPdf, &extension, file_bytes)
            .await?;
        let saved_job = self.job_repo.create_job(&job).await?;

        let activity = ActivityLog::upload_word_file(
            user_id,
            saved_job.id,
            original_filename,
            word_info.file_size_bytes as i64,
        );
        self.activity_log_repo.log_activity(&activity).await?;
        Ok(UploadResult { job: saved_job })
    }

    pub async fn upload_image_to_pdf(
        &self,
        user_id: Uuid,
        files: &[(Vec<u8>, String)],
        order: Option<&[usize]>,
    ) -> Result<UploadResult, ApplicationError> {
        if files.is_empty() {
            return Err(ApplicationError::InvalidFile(
                "At least one image is required".into(),
            ));
        }
        if files.len() > 50 {
            return Err(ApplicationError::InvalidFile(
                "Maximum 50 images per upload".into(),
            ));
        }

        let ordered_indices = if let Some(ord) = order {
            if ord.len() != files.len() {
                return Err(ApplicationError::InvalidFile(
                    "Order length must match number of files".into(),
                ));
            }
            ord.to_vec()
        } else {
            (0..files.len()).collect()
        };

        let job_id = Uuid::new_v4();
        let mut total_size: i64 = 0;

        for &idx in &ordered_indices {
            let (file_bytes, original_name) = &files[idx];
            let extension = original_name
                .rsplit('.')
                .next()
                .unwrap_or("")
                .to_lowercase();
            let _ = self.validators.image.validate(file_bytes, &extension)?;
            total_size += file_bytes.len() as i64;
        }

        for (seq, &idx) in ordered_indices.iter().enumerate() {
            let (file_bytes, original_name) = &files[idx];
            let extension = original_name
                .rsplit('.')
                .next()
                .unwrap_or("")
                .to_lowercase();
            self.storage
                .save_image_input(user_id, job_id, seq, &extension, file_bytes)
                .await?;
        }

        let input_path = self.storage.image_dir_relative_path(user_id, job_id);
        let job = ConversionJob::new_with_id(job_id, user_id, JobType::ImageToPdf, input_path);
        let saved_job = self.job_repo.create_job(&job).await?;

        let activity = ActivityLog::upload_images(user_id, saved_job.id, files.len(), total_size);
        self.activity_log_repo.log_activity(&activity).await?;
        Ok(UploadResult { job: saved_job })
    }

    pub async fn upload_pdf_to_image(
        &self,
        user_id: Uuid,
        file_bytes: &[u8],
        original_filename: &str,
    ) -> Result<UploadResult, ApplicationError> {
        let extension = original_filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_lowercase();
        if extension != "pdf" {
            return Err(ApplicationError::InvalidFile(
                "Only PDF files are accepted".into(),
            ));
        }
        let pdf_info = self.validators.pdf.validate(file_bytes)?;
        let job_id = Uuid::new_v4();
        let input_path = self
            .storage
            .input_relative_path(user_id, job_id, &extension);
        let job = ConversionJob::new_with_id(job_id, user_id, JobType::PdfToImage, input_path);
        self.storage
            .save_input(user_id, job_id, JobType::PdfToImage, &extension, file_bytes)
            .await?;
        let saved_job = self.job_repo.create_job(&job).await?;

        let activity = ActivityLog::upload_pdf_to_image(
            user_id,
            saved_job.id,
            original_filename,
            pdf_info.file_size_bytes as i64,
            pdf_info.page_count,
        );
        self.activity_log_repo.log_activity(&activity).await?;
        Ok(UploadResult { job: saved_job })
    }

    pub async fn upload_excel_to_pdf(
        &self,
        user_id: Uuid,
        file_bytes: &[u8],
        original_filename: &str,
    ) -> Result<UploadResult, ApplicationError> {
        let extension = original_filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_lowercase();
        if !matches!(extension.as_str(), "xls" | "xlsx") {
            return Err(ApplicationError::InvalidFile(
                "Only XLS/XLSX files are accepted".into(),
            ));
        }
        let excel_info = self.validators.excel.validate(file_bytes, &extension)?;
        let job_id = Uuid::new_v4();
        let input_path = self
            .storage
            .input_relative_path(user_id, job_id, &extension);
        let job = ConversionJob::new_with_id(job_id, user_id, JobType::ExcelToPdf, input_path);
        self.storage
            .save_input(user_id, job_id, JobType::ExcelToPdf, &extension, file_bytes)
            .await?;
        let saved_job = self.job_repo.create_job(&job).await?;

        let activity = ActivityLog::upload_excel_file(
            user_id,
            saved_job.id,
            original_filename,
            excel_info.file_size_bytes as i64,
        );
        self.activity_log_repo.log_activity(&activity).await?;
        Ok(UploadResult { job: saved_job })
    }

    pub async fn upload_ppt_to_pdf(
        &self,
        user_id: Uuid,
        file_bytes: &[u8],
        original_filename: &str,
    ) -> Result<UploadResult, ApplicationError> {
        let extension = original_filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_lowercase();
        if !matches!(extension.as_str(), "ppt" | "pptx") {
            return Err(ApplicationError::InvalidFile(
                "Only PPT/PPTX files are accepted".into(),
            ));
        }
        let ppt_info = self.validators.ppt.validate(file_bytes, &extension)?;
        let job_id = Uuid::new_v4();
        let input_path = self
            .storage
            .input_relative_path(user_id, job_id, &extension);
        let job = ConversionJob::new_with_id(job_id, user_id, JobType::PptToPdf, input_path);
        self.storage
            .save_input(user_id, job_id, JobType::PptToPdf, &extension, file_bytes)
            .await?;
        let saved_job = self.job_repo.create_job(&job).await?;

        let activity = ActivityLog::upload_ppt_file(
            user_id,
            saved_job.id,
            original_filename,
            ppt_info.file_size_bytes as i64,
        );
        self.activity_log_repo.log_activity(&activity).await?;
        Ok(UploadResult { job: saved_job })
    }

    pub async fn upload_pdf_to_excel(
        &self,
        user_id: Uuid,
        file_bytes: &[u8],
        original_filename: &str,
    ) -> Result<UploadResult, ApplicationError> {
        let extension = original_filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_lowercase();
        if extension != "pdf" {
            return Err(ApplicationError::InvalidFile(
                "Only PDF files are accepted".into(),
            ));
        }
        let pdf_info = self.validators.pdf.validate(file_bytes)?;
        let job_id = Uuid::new_v4();
        let input_path = self
            .storage
            .input_relative_path(user_id, job_id, &extension);
        let job = ConversionJob::new_with_id(job_id, user_id, JobType::PdfToExcel, input_path);
        self.storage
            .save_input(user_id, job_id, JobType::PdfToExcel, &extension, file_bytes)
            .await?;
        let saved_job = self.job_repo.create_job(&job).await?;

        let activity = ActivityLog::upload_pdf_to_excel(
            user_id,
            saved_job.id,
            original_filename,
            pdf_info.file_size_bytes as i64,
            pdf_info.page_count,
        );
        self.activity_log_repo.log_activity(&activity).await?;
        Ok(UploadResult { job: saved_job })
    }

    pub async fn upload_pdf_to_ppt(
        &self,
        user_id: Uuid,
        file_bytes: &[u8],
        original_filename: &str,
    ) -> Result<UploadResult, ApplicationError> {
        let extension = original_filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_lowercase();
        if extension != "pdf" {
            return Err(ApplicationError::InvalidFile(
                "Only PDF files are accepted".into(),
            ));
        }
        let pdf_info = self.validators.pdf.validate(file_bytes)?;
        let job_id = Uuid::new_v4();
        let input_path = self
            .storage
            .input_relative_path(user_id, job_id, &extension);
        let job = ConversionJob::new_with_id(job_id, user_id, JobType::PdfToPpt, input_path);
        self.storage
            .save_input(user_id, job_id, JobType::PdfToPpt, &extension, file_bytes)
            .await?;
        let saved_job = self.job_repo.create_job(&job).await?;

        let activity = ActivityLog::upload_pdf_to_ppt(
            user_id,
            saved_job.id,
            original_filename,
            pdf_info.file_size_bytes as i64,
            pdf_info.page_count,
        );
        self.activity_log_repo.log_activity(&activity).await?;
        Ok(UploadResult { job: saved_job })
    }

    pub async fn create_compress_pdf_draft(
        &self,
        user_id: Uuid,
        file_bytes: &[u8],
        original_filename: &str,
        level: CompressionLevel,
    ) -> Result<DraftResult, ApplicationError> {
        let extension = original_filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_lowercase();
        if extension != "pdf" {
            return Err(ApplicationError::InvalidFile(
                "Only PDF files are accepted".into(),
            ));
        }

        let pdf_info = self.validators.pdf.validate(file_bytes)?;
        let job_id = Uuid::new_v4();
        let input_path = self
            .storage
            .input_relative_path(user_id, job_id, &extension);

        self.storage
            .save_input(
                user_id,
                job_id,
                JobType::CompressPdf,
                &extension,
                file_bytes,
            )
            .await?;

        let mut job = ConversionJob::new_with_id(job_id, user_id, JobType::CompressPdf, input_path);
        job.metadata = Some(serde_json::json!({
            METADATA_COMPRESS_LEVEL: level.as_str(),
        }));

        let saved_job = self.job_repo.create_job(&job).await?;

        let activity = ActivityLog::compress_pdf(
            user_id,
            saved_job.id,
            original_filename,
            pdf_info.file_size_bytes as i64,
            0,
            level.as_str(),
            pdf_info.page_count,
        );
        self.activity_log_repo.log_activity(&activity).await?;

        Ok(DraftResult { job: saved_job })
    }

    pub async fn create_merge_pdf_draft(
        &self,
        user_id: Uuid,
        files: &[(Vec<u8>, String)],
        order: Option<&[usize]>,
    ) -> Result<DraftResult, ApplicationError> {
        if files.is_empty() {
            return Err(ApplicationError::InvalidFile(
                "At least one PDF is required".into(),
            ));
        }
        if files.len() > 50 {
            return Err(ApplicationError::InvalidFile(
                "Maximum 50 PDFs per merge".into(),
            ));
        }

        let ordered_indices = if let Some(ord) = order {
            if ord.len() != files.len() {
                return Err(ApplicationError::InvalidFile(
                    "Order length must match number of files".into(),
                ));
            }
            // Spec requires range + uniqueness checks — length alone is not enough
            // (e.g. order=[5,5] with 2 files has len==2 but panics on files[5]).
            let mut seen = std::collections::HashSet::with_capacity(ord.len());
            for &i in ord {
                if i >= files.len() {
                    return Err(ApplicationError::InvalidFile(format!(
                        "order index {i} is out of range (0..{})",
                        files.len()
                    )));
                }
                if !seen.insert(i) {
                    return Err(ApplicationError::InvalidFile(format!(
                        "order contains duplicate index {i}"
                    )));
                }
            }
            ord.to_vec()
        } else {
            (0..files.len()).collect()
        };

        let mut total_pages = 0usize;
        let mut input_size_bytes = 0u64;
        for &idx in &ordered_indices {
            // idx is validated above (or identity 0..n), so this index is always in-bounds.
            let (file_bytes, original_name) = &files[idx];
            let extension = original_name
                .rsplit('.')
                .next()
                .unwrap_or("")
                .to_lowercase();
            if extension != "pdf" {
                return Err(ApplicationError::InvalidFile(
                    "Only PDF files are accepted".into(),
                ));
            }
            let pdf_info = self.validators.pdf.validate(file_bytes)?;
            total_pages += pdf_info.page_count;
            input_size_bytes += file_bytes.len() as u64;
        }

        // Soft cap: in-memory merge loads every input at once. Reject pathological totals.
        const MAX_MERGE_TOTAL_BYTES: u64 = 100 * 1024 * 1024; // 100 MiB
        if input_size_bytes > MAX_MERGE_TOTAL_BYTES {
            return Err(ApplicationError::InvalidFile(format!(
                "combined PDF size {input_size_bytes} bytes exceeds merge limit of {MAX_MERGE_TOTAL_BYTES} bytes"
            )));
        }

        let job_id = Uuid::new_v4();
        // Persist files ALREADY in final merge order (seq 0 = first page of output).
        // Worker must NOT re-apply order metadata — that would reverse/scramble again.
        for (seq, &idx) in ordered_indices.iter().enumerate() {
            let (file_bytes, _) = &files[idx];
            self.storage
                .save_pdf_input(user_id, job_id, seq, file_bytes)
                .await?;
        }

        let input_path = self.storage.pdf_dir_relative_path(user_id, job_id);

        let mut job = ConversionJob::new_with_id(job_id, user_id, JobType::MergePdf, input_path);
        if order.is_some() {
            let raw: Vec<usize> = ordered_indices.clone();
            job.metadata = Some(serde_json::json!({ METADATA_MERGE_ORDER: raw }));
        }

        let saved_job = self.job_repo.create_job(&job).await?;

        let activity = ActivityLog::merge_pdf(
            user_id,
            saved_job.id,
            files.len(),
            total_pages,
            input_size_bytes as i64,
            0,
        );
        self.activity_log_repo.log_activity(&activity).await?;

        Ok(DraftResult { job: saved_job })
    }

    pub async fn create_extract_pdf_text_draft(
        &self,
        user_id: Uuid,
        file_bytes: &[u8],
        original_filename: &str,
    ) -> Result<DraftResult, ApplicationError> {
        let extension = original_filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_lowercase();
        if extension != "pdf" {
            return Err(ApplicationError::InvalidFile(
                "Only PDF files are accepted".into(),
            ));
        }

        let pdf_info = self.validators.pdf.validate(file_bytes)?;
        let job_id = Uuid::new_v4();
        let input_path = self
            .storage
            .input_relative_path(user_id, job_id, &extension);

        self.storage
            .save_input(
                user_id,
                job_id,
                JobType::ExtractPdfText,
                &extension,
                file_bytes,
            )
            .await?;

        let job = ConversionJob::new_with_id(job_id, user_id, JobType::ExtractPdfText, input_path);
        let saved_job = self.job_repo.create_job(&job).await?;

        let activity = ActivityLog::extract_pdf_text(
            user_id,
            saved_job.id,
            original_filename,
            pdf_info.page_count,
            0,
            0,
            pdf_info.file_size_bytes as i64,
        );
        self.activity_log_repo.log_activity(&activity).await?;

        Ok(DraftResult { job: saved_job })
    }

    pub async fn create_split_pdf_draft(
        &self,
        user_id: Uuid,
        file_bytes: &[u8],
        original_filename: &str,
        ranges_spec: &str,
    ) -> Result<DraftResult, ApplicationError> {
        let extension = original_filename
            .rsplit('.')
            .next()
            .unwrap_or("")
            .to_lowercase();
        if extension != "pdf" {
            return Err(ApplicationError::InvalidFile(
                "Only PDF files are accepted".into(),
            ));
        }

        let pdf_info = self.validators.pdf.validate(file_bytes)?;

        let ranges = parse_page_ranges(ranges_spec)
            .map_err(|msg| ApplicationError::InvalidFile(format!("Invalid ranges: {}", msg)))?;
        if ranges.is_empty() {
            return Err(ApplicationError::InvalidFile(
                "ranges must contain at least one segment".into(),
            ));
        }
        if ranges.len() > MAX_PAGE_RANGES {
            return Err(ApplicationError::InvalidFile(format!(
                "Maximum {} page ranges are allowed",
                MAX_PAGE_RANGES
            )));
        }
        validate_ranges_against_page_count(&ranges, pdf_info.page_count)
            .map_err(|msg| ApplicationError::InvalidFile(format!("Invalid ranges: {}", msg)))?;

        let job_id = Uuid::new_v4();
        let input_path = self
            .storage
            .input_relative_path(user_id, job_id, &extension);
        self.storage
            .save_input(user_id, job_id, JobType::SplitPdf, &extension, file_bytes)
            .await?;

        let mut job = ConversionJob::new_with_id(job_id, user_id, JobType::SplitPdf, input_path);
        job.metadata = Some(serde_json::json!({
            METADATA_SPLIT_RANGES: ranges_spec,
        }));

        let saved_job = self.job_repo.create_job(&job).await?;

        let normalized: Vec<String> = ranges.iter().map(|r| r.to_spec_string()).collect();
        let activity = ActivityLog::split_pdf(
            user_id,
            saved_job.id,
            original_filename,
            pdf_info.page_count,
            0,
            file_bytes.len() as i64,
            0,
            &normalized,
        );
        self.activity_log_repo.log_activity(&activity).await?;

        Ok(DraftResult { job: saved_job })
    }

    pub async fn list_my_conversion_jobs(
        &self,
        user_id: Uuid,
        page: u32,
        per_page: u32,
        status: Option<JobStatus>,
    ) -> Result<(Vec<ConversionJob>, u64), ApplicationError> {
        let page = page.max(1);
        let per_page = per_page.clamp(1, 100);

        let result = self
            .job_repo
            .find_by_user(user_id, page, per_page, status)
            .await?;

        Ok(result)
    }

    pub async fn get_conversion_job_status(
        &self,
        job_id: Uuid,
        user_id: Uuid,
    ) -> Result<ConversionJob, ApplicationError> {
        let job = self
            .job_repo
            .find_by_id(job_id)
            .await?
            .ok_or(ApplicationError::JobNotFound)?;

        if job.user_id != user_id {
            return Err(ApplicationError::JobNotFound);
        }

        Ok(job)
    }

    /// Validate ownership + terminal/done status for download and return the job.
    /// Used by download handlers to build presigned-URL fast paths before fetching bytes.
    pub async fn get_downloadable_job(
        &self,
        user_id: Uuid,
        job_id: Uuid,
    ) -> Result<ConversionJob, ApplicationError> {
        let job = self
            .job_repo
            .find_by_id(job_id)
            .await?
            .ok_or(ApplicationError::JobNotFound)?;

        if job.user_id != user_id {
            return Err(ApplicationError::JobNotFound);
        }

        if job.status != JobStatus::Done {
            return Err(ApplicationError::JobNotDone);
        }

        if job.output_file.is_none() {
            return Err(ApplicationError::StorageError(
                "Output file is missing".to_string(),
            ));
        }

        Ok(job)
    }

    pub async fn delete_draft_job(
        &self,
        job_id: Uuid,
        user_id: Uuid,
    ) -> Result<(), ApplicationError> {
        let job = self
            .job_repo
            .find_by_id(job_id)
            .await?
            .ok_or(ApplicationError::JobNotFound)?;

        if job.user_id != user_id {
            return Err(ApplicationError::JobNotFound);
        }

        if job.status != JobStatus::Draft {
            return Err(ApplicationError::JobNotDraft);
        }

        self.storage.delete_job_files(user_id, job_id).await?;
        self.job_repo.delete_draft(job_id).await?;

        let activity = ActivityLog::delete_job(user_id, job_id);
        if let Err(err) = self.activity_log_repo.log_activity(&activity).await {
            log::error!("Failed to log deletion for job {}: {}", job_id, err);
        }

        Ok(())
    }

    pub async fn enqueue_conversion_job(
        &self,
        job_id: Uuid,
        user_id: Uuid,
    ) -> Result<ConversionJob, ApplicationError> {
        let mut job = self
            .job_repo
            .find_by_id(job_id)
            .await?
            .ok_or(ApplicationError::JobNotFound)?;

        if job.user_id != user_id {
            return Err(ApplicationError::JobNotFound);
        }

        if !job.status.can_enqueue() {
            return Err(ApplicationError::JobNotDraft);
        }
        job.enqueue().map_err(ApplicationError::from_display)?;

        let queued_job = self
            .job_repo
            .update_status(job.id, JobStatus::Queued, None, None, None)
            .await?;

        let activity = ActivityLog::confirm_job(user_id, job_id);
        if let Err(err) = self.activity_log_repo.log_activity(&activity).await {
            log::error!("Failed to log confirm for job {}: {}", job_id, err);
        }

        Ok(queued_job)
    }

    pub async fn download_converted_file(
        &self,
        user_id: Uuid,
        job_id: Uuid,
    ) -> Result<DownloadConvertedFileResult, ApplicationError> {
        let job = self
            .job_repo
            .find_by_id(job_id)
            .await?
            .ok_or(ApplicationError::JobNotFound)?;

        if job.user_id != user_id {
            return Err(ApplicationError::JobNotFound);
        }

        if job.status != JobStatus::Done {
            return Err(ApplicationError::JobNotDone);
        }

        if job.output_file.is_none() {
            return Err(ApplicationError::StorageError(
                "Output file is missing".to_string(),
            ));
        }

        let bytes = self.storage.read_output(job.id, job.job_type).await?;

        let file_name = format!("converted-{}.{}", job.id, job.job_type.output_extension());

        let content_type = content_type_for(job.job_type).to_string();

        let activity = ActivityLog::download_file(user_id, job.id, &file_name);

        if let Err(err) = self.activity_log_repo.log_activity(&activity).await {
            log::error!("Failed to log download for job {}: {}", job.id, err);
        }

        Ok(DownloadConvertedFileResult {
            bytes,
            file_name,
            content_type,
        })
    }

    pub async fn download_page(
        &self,
        user_id: Uuid,
        job_id: Uuid,
        page: u32,
    ) -> Result<DownloadConvertedFileResult, ApplicationError> {
        let job = self
            .job_repo
            .find_by_id(job_id)
            .await?
            .ok_or(ApplicationError::JobNotFound)?;

        if job.user_id != user_id {
            return Err(ApplicationError::JobNotFound);
        }

        if job.status != JobStatus::Done {
            return Err(ApplicationError::JobNotDone);
        }

        let bytes = self.storage.read_page_image(job.id, page).await?;
        let file_name = format!("page_{:03}.png", page);

        let activity = ActivityLog::download_file(user_id, job.id, &file_name);
        if let Err(err) = self.activity_log_repo.log_activity(&activity).await {
            log::error!("Failed to log download for job {}: {}", job.id, err);
        }

        Ok(DownloadConvertedFileResult {
            bytes,
            file_name,
            content_type: "image/png".to_string(),
        })
    }
}

/// Pack split PDF parts into a ZIP archive. Entry naming mirrors `pdf-to-image`:
/// ranges with `start < end` → `part_{seq:03}_pages_{start}-{end}.pdf`,
/// single pages → `part_{seq:03}_page_{n}.pdf`.
pub fn create_split_zip(parts: &[SplitPdfPart]) -> Result<Vec<u8>, ApplicationError> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let mut buf = std::io::Cursor::new(Vec::new());
    let mut zip_writer = zip::ZipWriter::new(&mut buf);
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);

    for (seq, part) in parts.iter().enumerate() {
        let name = if part.range.start == part.range.end {
            format!("part_{:03}_page_{}.pdf", seq + 1, part.range.start)
        } else {
            format!(
                "part_{:03}_pages_{}-{}.pdf",
                seq + 1,
                part.range.start,
                part.range.end
            )
        };
        zip_writer
            .start_file(&name, options)
            .map_err(|e| ApplicationError::Unexpected(Box::new(e)))?;
        zip_writer
            .write_all(&part.bytes)
            .map_err(|e| ApplicationError::Unexpected(Box::new(e)))?;
    }

    zip_writer
        .finish()
        .map_err(|e| ApplicationError::Unexpected(Box::new(e)))?;
    Ok(buf.into_inner())
}
