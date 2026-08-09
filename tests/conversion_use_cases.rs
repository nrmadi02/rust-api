mod support;

use std::sync::Arc;

use support::fixtures::{minimal_docx_bytes, minimal_png_bytes, minimal_valid_pdf, minimal_valid_pptx, minimal_valid_xlsx};
use support::mocks::{
    MockActivityLogRepo, MockJobRepo, MockPdfValidator, MockStorage, MockUnavailableCompressor,
    conversion_service, conversion_service_with_compressor, conversion_service_with_pdf_validator,
};
use task_tools::application::error::ApplicationError;
use task_tools::domain::conversion_job::{
    ConversionJob, ConversionJobRepository, JobStatus, JobType,
};
use task_tools::domain::storage::StorageRepository;
use uuid::Uuid;

#[tokio::test]
async fn extract_pdf_text_creates_draft_job_and_logs_activity() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let service = conversion_service(
        job_repo.clone(),
        activity_repo.clone(),
        storage.clone(),
        temp.path().to_path_buf(),
    );

    let user_id = Uuid::new_v4();
    let pdf = minimal_valid_pdf();

    let result = service
        .create_extract_pdf_text_draft(user_id, &pdf, "sample.pdf")
        .await
        .expect("extract draft should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::ExtractPdfText);
    assert_eq!(result.job.user_id, user_id);

    let job = job_repo
        .find_by_id(result.job.id)
        .await
        .expect("find job")
        .expect("job exists");
    assert_eq!(job.status, JobStatus::Draft);
    assert_eq!(job.job_type, JobType::ExtractPdfText);

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "extract_pdf_text");
}

#[tokio::test]
async fn extract_pdf_text_rejects_non_pdf_extension() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let err = service
        .create_extract_pdf_text_draft(Uuid::new_v4(), b"%PDF-1.4", "notes.txt")
        .await
        .expect_err("txt upload should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn split_pdf_creates_draft_job_and_logs_activity() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let mut validator = MockPdfValidator::default_info();
    validator.info.page_count = 3;
    let service = conversion_service_with_pdf_validator(
        job_repo.clone(),
        activity_repo.clone(),
        storage.clone(),
        temp.path().to_path_buf(),
        Arc::new(validator),
    );

    let user_id = Uuid::new_v4();
    let pdf = minimal_valid_pdf();

    let result = service
        .create_split_pdf_draft(user_id, &pdf, "sample.pdf", "1-2,3")
        .await
        .expect("split draft should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::SplitPdf);
    assert_eq!(result.job.user_id, user_id);

    let job = job_repo
        .find_by_id(result.job.id)
        .await
        .expect("find job")
        .expect("job exists");
    assert_eq!(job.status, JobStatus::Draft);
    assert_eq!(job.job_type, JobType::SplitPdf);
    let metadata = job.metadata.as_ref().expect("metadata present");
    assert_eq!(metadata["ranges"], "1-2,3");

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "split_pdf");
}

#[tokio::test]
async fn split_pdf_rejects_non_pdf_extension() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let err = service
        .create_split_pdf_draft(Uuid::new_v4(), b"%PDF-1.4", "notes.txt", "1-2")
        .await
        .expect_err("txt upload should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn split_pdf_rejects_invalid_ranges() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let err = service
        .create_split_pdf_draft(Uuid::new_v4(), &minimal_valid_pdf(), "sample.pdf", "3-1")
        .await
        .expect_err("invalid ranges should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn split_pdf_rejects_range_exceeding_page_count() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    // MockPdfValidator reports page_count = 1, so "2" exceeds it.
    let err = service
        .create_split_pdf_draft(Uuid::new_v4(), &minimal_valid_pdf(), "sample.pdf", "2")
        .await
        .expect_err("range exceeding page count should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn merge_pdf_creates_draft_job_and_logs_activity() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let service = conversion_service(
        job_repo.clone(),
        activity_repo.clone(),
        storage.clone(),
        temp.path().to_path_buf(),
    );

    let user_id = Uuid::new_v4();
    let pdf_a = minimal_valid_pdf();
    let pdf_b = minimal_valid_pdf();

    let files = vec![
        (pdf_a.clone(), "a.pdf".to_string()),
        (pdf_b.clone(), "b.pdf".to_string()),
    ];

    let result = service
        .create_merge_pdf_draft(user_id, &files, None)
        .await
        .expect("merge draft should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::MergePdf);
    assert_eq!(result.job.user_id, user_id);

    let job = job_repo
        .find_by_id(result.job.id)
        .await
        .expect("find job")
        .expect("job exists");
    assert_eq!(job.status, JobStatus::Draft);
    assert_eq!(job.job_type, JobType::MergePdf);

    let pdfs_dir = temp
        .path()
        .join("uploads")
        .join(user_id.to_string())
        .join(result.job.id.to_string())
        .join("pdfs");
    let entries = std::fs::read_dir(&pdfs_dir)
        .expect("pdfs dir exists")
        .count();
    assert_eq!(entries, 2);

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "merge_pdf");
}

#[tokio::test]
async fn merge_pdf_rejects_empty_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let err = service
        .create_merge_pdf_draft(Uuid::new_v4(), &[], None)
        .await
        .expect_err("empty files should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn merge_pdf_rejects_order_length_mismatch() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let pdf = minimal_valid_pdf();
    let files = vec![(pdf, "a.pdf".to_string())];
    let order = [0usize, 1usize];

    let err = service
        .create_merge_pdf_draft(Uuid::new_v4(), &files, Some(&order))
        .await
        .expect_err("order mismatch should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn merge_pdf_rejects_out_of_range_order_index() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let pdf = minimal_valid_pdf();
    let files = vec![
        (pdf.clone(), "a.pdf".to_string()),
        (pdf, "b.pdf".to_string()),
    ];
    // length matches, but index 5 is OOB — must not panic
    let order = [5usize, 0usize];

    let err = service
        .create_merge_pdf_draft(Uuid::new_v4(), &files, Some(&order))
        .await
        .expect_err("out-of-range order must fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn merge_pdf_rejects_duplicate_order_index() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let pdf = minimal_valid_pdf();
    let files = vec![
        (pdf.clone(), "a.pdf".to_string()),
        (pdf, "b.pdf".to_string()),
    ];
    let order = [0usize, 0usize];

    let err = service
        .create_merge_pdf_draft(Uuid::new_v4(), &files, Some(&order))
        .await
        .expect_err("duplicate order must fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}




#[tokio::test]
async fn merge_pdf_rejects_non_pdf_extension() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let files = vec![(b"hello".to_vec(), "notes.txt".to_string())];

    let err = service
        .create_merge_pdf_draft(Uuid::new_v4(), &files, None)
        .await
        .expect_err("non-pdf should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn compress_pdf_creates_draft_job_and_logs_activity() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let service = conversion_service(
        job_repo.clone(),
        activity_repo.clone(),
        storage.clone(),
        temp.path().to_path_buf(),
    );

    let user_id = Uuid::new_v4();
    let pdf = minimal_valid_pdf();

    let result = service
        .create_compress_pdf_draft(
            user_id,
            &pdf,
            "sample.pdf",
            task_tools::domain::pdf_compressor::CompressionLevel::Medium,
        )
        .await
        .expect("compress draft should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::CompressPdf);
    assert_eq!(result.job.user_id, user_id);

    let job = job_repo
        .find_by_id(result.job.id)
        .await
        .expect("find job")
        .expect("job exists");
    assert_eq!(job.status, JobStatus::Draft);
    assert_eq!(job.job_type, JobType::CompressPdf);
    let metadata = job.metadata.as_ref().expect("metadata present");
    assert_eq!(metadata["level"], "medium");

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "compress_pdf");
}

#[tokio::test]
async fn compress_pdf_rejects_non_pdf_extension() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let err = service
        .create_compress_pdf_draft(
            Uuid::new_v4(),
            b"%PDF-1.4",
            "notes.txt",
            task_tools::domain::pdf_compressor::CompressionLevel::Low,
        )
        .await
        .expect_err("txt upload should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn compress_pdf_draft_does_not_report_compression_unavailable() {
    // Karena kompresi sekarang async, request draft tidak menjalankan kompresi
    // dan tidak boleh gagal karena compressor unavailable.
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service_with_compressor(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
        Arc::new(MockUnavailableCompressor),
    );

    let result = service
        .create_compress_pdf_draft(
            Uuid::new_v4(),
            &minimal_valid_pdf(),
            "sample.pdf",
            task_tools::domain::pdf_compressor::CompressionLevel::High,
        )
        .await
        .expect("draft creation should succeed despite unavailable compressor");
    assert_eq!(result.job.status, JobStatus::Draft);
}

#[tokio::test]
async fn upload_pdf_to_word_creates_draft_job_and_logs_activity() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let service = conversion_service(
        job_repo.clone(),
        activity_repo.clone(),
        storage,
        temp.path().to_path_buf(),
    );

    let user_id = Uuid::new_v4();
    let pdf = minimal_valid_pdf();

    let result = service
        .upload_pdf_to_word(user_id, &pdf, "sample.pdf")
        .await
        .expect("upload should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::PdfToWord);
    assert_eq!(result.job.user_id, user_id);

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "upload_pdf");
}

#[tokio::test]
async fn upload_excel_to_pdf_creates_draft_job() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let service = conversion_service(
        job_repo.clone(),
        activity_repo.clone(),
        storage,
        temp.path().to_path_buf(),
    );

    let user_id = Uuid::new_v4();
    let xlsx = minimal_valid_xlsx();

    let result = service
        .upload_excel_to_pdf(user_id, &xlsx, "spreadsheet.xlsx")
        .await
        .expect("upload should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::ExcelToPdf);
    assert_eq!(result.job.user_id, user_id);

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "upload_excel");
}

#[tokio::test]
async fn upload_ppt_to_pdf_creates_draft_job() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let service = conversion_service(
        job_repo.clone(),
        activity_repo.clone(),
        storage,
        temp.path().to_path_buf(),
    );

    let user_id = Uuid::new_v4();
    let pptx = minimal_valid_pptx();

    let result = service
        .upload_ppt_to_pdf(user_id, &pptx, "slides.pptx")
        .await
        .expect("upload should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::PptToPdf);
    assert_eq!(result.job.user_id, user_id);

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "upload_ppt");
}

#[tokio::test]
async fn upload_pdf_to_excel_creates_draft_job() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let service = conversion_service(
        job_repo.clone(),
        activity_repo.clone(),
        storage,
        temp.path().to_path_buf(),
    );

    let user_id = Uuid::new_v4();
    let pdf = minimal_valid_pdf();

    let result = service
        .upload_pdf_to_excel(user_id, &pdf, "sample.pdf")
        .await
        .expect("upload should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::PdfToExcel);
    assert_eq!(result.job.user_id, user_id);

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "upload_pdf_to_excel");
}

#[tokio::test]
async fn upload_pdf_to_ppt_creates_draft_job() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let service = conversion_service(
        job_repo.clone(),
        activity_repo.clone(),
        storage,
        temp.path().to_path_buf(),
    );

    let user_id = Uuid::new_v4();
    let pdf = minimal_valid_pdf();

    let result = service
        .upload_pdf_to_ppt(user_id, &pdf, "sample.pdf")
        .await
        .expect("upload should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::PdfToPpt);
    assert_eq!(result.job.user_id, user_id);

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "upload_pdf_to_ppt");
}

#[tokio::test]
async fn upload_rejects_non_pdf_extension() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let err = service
        .upload_pdf_to_word(Uuid::new_v4(), b"%PDF-1.4", "notes.txt")
        .await
        .expect_err("txt upload should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn get_conversion_job_status_enforces_ownership() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let owner_id = Uuid::new_v4();
    let other_user = Uuid::new_v4();
    let job = ConversionJob::new(owner_id, JobType::PdfToWord, "uploads/input.pdf".into());
    job_repo.seed(job.clone()).await;

    let service = conversion_service(
        job_repo,
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let owned = service
        .get_conversion_job_status(job.id, owner_id)
        .await
        .expect("owner should access job");
    assert_eq!(owned.id, job.id);

    let err = service
        .get_conversion_job_status(job.id, other_user)
        .await
        .expect_err("other user should not access job");
    assert!(matches!(err, ApplicationError::JobNotFound));
}

#[tokio::test]
async fn delete_draft_job_only_allows_draft_status() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let user_id = Uuid::new_v4();

    let draft = ConversionJob::new(user_id, JobType::PdfToWord, "uploads/input.pdf".into());
    job_repo.seed(draft.clone()).await;

    let mut queued = ConversionJob::new(user_id, JobType::PdfToWord, "uploads/input2.pdf".into());
    queued.enqueue().expect("enqueue");
    job_repo.seed(queued.clone()).await;

    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");
    storage
        .save_input(
            user_id,
            draft.id,
            JobType::PdfToWord,
            "pdf",
            &minimal_valid_pdf(),
        )
        .await
        .expect("save draft input");

    let service = conversion_service(
        job_repo.clone(),
        Arc::new(MockActivityLogRepo::new()),
        storage,
        temp.path().to_path_buf(),
    );

    service
        .delete_draft_job(draft.id, user_id)
        .await
        .expect("draft delete should succeed");
    assert_eq!(job_repo.delete_draft_calls().await, 1);

    let err = service
        .delete_draft_job(queued.id, user_id)
        .await
        .expect_err("queued job should not be deletable");
    assert!(matches!(err, ApplicationError::JobNotDraft));
}

#[tokio::test]
async fn list_jobs_returns_only_current_user_jobs() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let user_a = Uuid::new_v4();
    let user_b = Uuid::new_v4();

    job_repo
        .seed(ConversionJob::new(
            user_a,
            JobType::PdfToWord,
            "a1.pdf".into(),
        ))
        .await;
    job_repo
        .seed(ConversionJob::new(
            user_a,
            JobType::PdfToWord,
            "a2.pdf".into(),
        ))
        .await;
    job_repo
        .seed(ConversionJob::new(
            user_b,
            JobType::PdfToWord,
            "b1.pdf".into(),
        ))
        .await;

    let service = conversion_service(
        job_repo,
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let (jobs, total) = service
        .list_my_conversion_jobs(user_a, 1, 10, None)
        .await
        .expect("list should succeed");

    assert_eq!(total, 2);
    assert_eq!(jobs.len(), 2);
    assert!(jobs.iter().all(|j| j.user_id == user_a));
}

#[tokio::test]
async fn list_jobs_filters_by_status() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let user_id = Uuid::new_v4();

    let draft = ConversionJob::new(user_id, JobType::PdfToWord, "draft.pdf".into());
    let mut queued = ConversionJob::new(user_id, JobType::PdfToWord, "queued.pdf".into());
    queued.enqueue().expect("enqueue");

    job_repo.seed(draft.clone()).await;
    job_repo.seed(queued.clone()).await;

    let service = conversion_service(
        job_repo,
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let (draft_jobs, draft_total) = service
        .list_my_conversion_jobs(user_id, 1, 10, Some(JobStatus::Draft))
        .await
        .expect("list draft should succeed");
    assert_eq!(draft_total, 1);
    assert_eq!(draft_jobs[0].id, draft.id);

    let (queued_jobs, queued_total) = service
        .list_my_conversion_jobs(user_id, 1, 10, Some(JobStatus::Queued))
        .await
        .expect("list queued should succeed");
    assert_eq!(queued_total, 1);
    assert_eq!(queued_jobs[0].id, queued.id);

    let (_, done_total) = service
        .list_my_conversion_jobs(user_id, 1, 10, Some(JobStatus::Done))
        .await
        .expect("list done should succeed");
    assert_eq!(done_total, 0);
}

#[tokio::test]
async fn list_jobs_paginates_correctly() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let user_id = Uuid::new_v4();

    for i in 0..5 {
        job_repo
            .seed(ConversionJob::new(
                user_id,
                JobType::PdfToWord,
                format!("file{i}.pdf"),
            ))
            .await;
    }

    let service = conversion_service(
        job_repo,
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let (page1, total) = service
        .list_my_conversion_jobs(user_id, 1, 2, None)
        .await
        .expect("page 1 should succeed");
    assert_eq!(total, 5);
    assert_eq!(page1.len(), 2);

    let (page3, _) = service
        .list_my_conversion_jobs(user_id, 3, 2, None)
        .await
        .expect("page 3 should succeed");
    assert_eq!(page3.len(), 1);

    let (beyond, _) = service
        .list_my_conversion_jobs(user_id, 99, 2, None)
        .await
        .expect("out of range page should return empty");
    assert!(beyond.is_empty());
}

#[tokio::test]
async fn upload_word_to_pdf_creates_draft_job_and_logs_activity() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let service = conversion_service(
        job_repo.clone(),
        activity_repo.clone(),
        storage,
        temp.path().to_path_buf(),
    );

    let user_id = Uuid::new_v4();
    let docx = minimal_docx_bytes();

    let result = service
        .upload_word_to_pdf(user_id, &docx, "report.docx")
        .await
        .expect("upload should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::WordToPdf);
    assert_eq!(result.job.user_id, user_id);

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "upload_word");
}

#[tokio::test]
async fn upload_word_to_pdf_rejects_non_word_extension() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let err = service
        .upload_word_to_pdf(Uuid::new_v4(), &minimal_docx_bytes(), "notes.txt")
        .await
        .expect_err("txt upload should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn upload_image_to_pdf_creates_draft_job_with_ordered_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let service = conversion_service(
        job_repo.clone(),
        activity_repo.clone(),
        storage,
        temp.path().to_path_buf(),
    );

    let user_id = Uuid::new_v4();
    let files = vec![
        (minimal_png_bytes(), "a.png".to_string()),
        (minimal_png_bytes(), "b.png".to_string()),
    ];
    let order = [1usize, 0];

    let result = service
        .upload_image_to_pdf(user_id, &files, Some(&order))
        .await
        .expect("upload should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::ImageToPdf);
    assert_eq!(result.job.user_id, user_id);

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "upload_images");
}

#[tokio::test]
async fn upload_image_to_pdf_rejects_empty_file_list() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let files: Vec<(Vec<u8>, String)> = Vec::new();
    let err = service
        .upload_image_to_pdf(Uuid::new_v4(), &files, None)
        .await
        .expect_err("empty file list should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn upload_image_to_pdf_rejects_too_many_files() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let files: Vec<(Vec<u8>, String)> = (0..51)
        .map(|_| (minimal_png_bytes(), "x.png".to_string()))
        .collect();
    let err = service
        .upload_image_to_pdf(Uuid::new_v4(), &files, None)
        .await
        .expect_err("too many files should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn upload_image_to_pdf_rejects_invalid_order_length() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let files = vec![
        (minimal_png_bytes(), "a.png".to_string()),
        (minimal_png_bytes(), "b.png".to_string()),
    ];
    let order = [0usize, 1, 2];

    let err = service
        .upload_image_to_pdf(Uuid::new_v4(), &files, Some(&order))
        .await
        .expect_err("order length mismatch should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}

#[tokio::test]
async fn upload_pdf_to_image_creates_draft_job_and_logs_activity() {
    let temp = tempfile::tempdir().expect("tempdir");
    let job_repo = Arc::new(MockJobRepo::new());
    let activity_repo = Arc::new(MockActivityLogRepo::new());
    let storage = Arc::new(MockStorage::new(temp.path().to_path_buf()));
    storage.ensure_layout().await.expect("storage layout");

    let service = conversion_service(
        job_repo.clone(),
        activity_repo.clone(),
        storage,
        temp.path().to_path_buf(),
    );

    let user_id = Uuid::new_v4();
    let pdf = minimal_valid_pdf();

    let result = service
        .upload_pdf_to_image(user_id, &pdf, "doc.pdf")
        .await
        .expect("upload should succeed");

    assert_eq!(result.job.status, JobStatus::Draft);
    assert_eq!(result.job.job_type, JobType::PdfToImage);
    assert_eq!(result.job.user_id, user_id);

    let logs = activity_repo.logs().await;
    assert_eq!(logs.len(), 1);
    assert_eq!(logs[0].action, "upload_pdf_to_image");
}

#[tokio::test]
async fn upload_pdf_to_image_rejects_non_pdf_extension() {
    let temp = tempfile::tempdir().expect("tempdir");
    let service = conversion_service(
        Arc::new(MockJobRepo::new()),
        Arc::new(MockActivityLogRepo::new()),
        Arc::new(MockStorage::new(temp.path().to_path_buf())),
        temp.path().to_path_buf(),
    );

    let err = service
        .upload_pdf_to_image(Uuid::new_v4(), &minimal_valid_pdf(), "doc.txt")
        .await
        .expect_err("txt upload should fail");

    assert!(matches!(err, ApplicationError::InvalidFile(_)));
}
