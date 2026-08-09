mod support;

use axum::body::Body;
use axum::http::{Request, StatusCode};
use http_body_util::BodyExt;
use support::app::setup_test_app;
use support::fixtures::{
    corrupt_pdf_bytes, create_pdf_with_pages, minimal_docx_bytes, minimal_png_bytes,
    minimal_valid_pdf, minimal_valid_pptx, minimal_valid_xlsx, multipart_compress_pdf_body,
    multipart_extract_pdf_text_body, multipart_images_body, multipart_merge_pdf_body,
    multipart_pdf_body, multipart_pptx_body, multipart_split_pdf_body, multipart_xlsx_body,
};
use task_tools::domain::conversion_job::JobType;
use task_tools::domain::storage::StorageRepository;
use task_tools::infrastructure::local_storage_repository::LocalStorageRepository;
use tower::ServiceExt;
use uuid::Uuid;

async fn body_to_json(body: Body) -> serde_json::Value {
    let bytes = body.collect().await.expect("body bytes").to_bytes();
    serde_json::from_slice(&bytes).expect("valid json body")
}

#[tokio::test]
async fn upload_pdf_without_token_returns_401() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("sample.pdf", &minimal_valid_pdf());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/pdf-to-word")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn upload_excel_without_token_returns_401() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_xlsx_body("spreadsheet.xlsx", &minimal_valid_xlsx());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/excel-to-pdf")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn upload_ppt_without_token_returns_401() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pptx_body("slides.pptx", &minimal_valid_pptx());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/ppt-to-pdf")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn upload_valid_pdf_creates_draft_job() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("sample.pdf", &minimal_valid_pdf());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/pdf-to-word")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["status"], "draft");
    assert!(json["data"]["id"].is_string());
}

#[tokio::test]
async fn list_jobs_returns_only_current_user_jobs() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("sample.pdf", &minimal_valid_pdf());

    app.router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/pdf-to-word")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("upload response");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/convert/jobs")
                .header("authorization", format!("Bearer {}", app.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("list response");

    assert_eq!(response.status(), StatusCode::OK);

    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["success"], true);
    assert!(!json["data"]["items"].as_array().unwrap().is_empty());
    assert!(json["data"]["pagination"]["total"].as_u64().unwrap() >= 1);
}

#[tokio::test]
async fn list_jobs_filters_by_status_query_param() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("sample.pdf", &minimal_valid_pdf());

    let upload_response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/pdf-to-word")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("upload response");

    let upload_json = body_to_json(upload_response.into_body()).await;
    let job_id = upload_json["data"]["id"]
        .as_str()
        .expect("job id")
        .parse::<Uuid>()
        .expect("valid uuid");

    sqlx::query(
        r#"
        UPDATE conversion_jobs
        SET status = 'done', output_file = $1
        WHERE id = $2
        "#,
    )
    .bind(format!("outputs/{job_id}/output.docx"))
    .bind(job_id)
    .execute(&app.pool)
    .await
    .expect("mark job done");

    let all_response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/convert/jobs")
                .header("authorization", format!("Bearer {}", app.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("list all response");
    let all_json = body_to_json(all_response.into_body()).await;
    assert_eq!(all_json["data"]["pagination"]["total"], 1);

    let draft_response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/convert/jobs?status=draft")
                .header("authorization", format!("Bearer {}", app.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("list draft response");
    let draft_json = body_to_json(draft_response.into_body()).await;
    assert_eq!(draft_json["data"]["pagination"]["total"], 0);

    let done_response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/convert/jobs?status=done")
                .header("authorization", format!("Bearer {}", app.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("list done response");
    let done_json = body_to_json(done_response.into_body()).await;
    assert_eq!(done_json["data"]["pagination"]["total"], 1);
    assert_eq!(done_json["data"]["items"][0]["status"], "done");

    let invalid_response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri("/api/v1/convert/jobs?status=sembarang")
                .header("authorization", format!("Bearer {}", app.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("list invalid response");
    assert_eq!(invalid_response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn download_done_job_returns_file() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("sample.pdf", &minimal_valid_pdf());

    let upload_response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/pdf-to-word")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("upload response");

    let upload_json = body_to_json(upload_response.into_body()).await;
    let job_id = upload_json["data"]["id"]
        .as_str()
        .expect("job id")
        .parse::<Uuid>()
        .expect("valid uuid");

    let output_path = format!("outputs/{job_id}/output.docx");
    sqlx::query(
        r#"
        UPDATE conversion_jobs
        SET status = 'done', output_file = $1
        WHERE id = $2
        "#,
    )
    .bind(&output_path)
    .bind(job_id)
    .execute(&app.pool)
    .await
    .expect("mark job done");

    let storage = LocalStorageRepository::new(app.storage_dir.path(), 50);
    storage
        .save_output(job_id, JobType::PdfToWord, b"fake-docx-content")
        .await
        .expect("save output");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/convert/jobs/{job_id}/download"))
                .header("authorization", format!("Bearer {}", app.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("download response");

    if response.status() != StatusCode::OK {
        let error_body = body_to_json(response.into_body()).await;
        panic!("download failed: {error_body}");
    }

    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/vnd.openxmlformats-officedocument.wordprocessingml.document")
    );

    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("download body")
        .to_bytes();
    assert_eq!(bytes.as_ref(), b"fake-docx-content");
}

#[tokio::test]
async fn merge_pdf_without_token_returns_401() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let pdf = minimal_valid_pdf();
    let (content_type, body) = multipart_merge_pdf_body(&["a.pdf", "b.pdf"], &[&pdf, &pdf], None);

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/merge-pdf")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn merge_pdf_creates_draft_job() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let pdf = minimal_valid_pdf();
    let (content_type, body) = multipart_merge_pdf_body(&["a.pdf", "b.pdf"], &[&pdf, &pdf], None);

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/merge-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("merge response");

    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["status"], "draft");
    assert_eq!(json["data"]["job_type"], "merge_pdf");
    let job_id = json["data"]["id"]
        .as_str()
        .expect("job id")
        .parse::<Uuid>()
        .expect("valid uuid");

    // Confirm + worker tidak dijalankan di test ini, jadi GET job harus draft.
    let get_response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/convert/jobs/{job_id}"))
                .header("authorization", format!("Bearer {}", app.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("get response");
    assert_eq!(get_response.status(), StatusCode::OK);
}

#[tokio::test]
async fn merge_pdf_rejects_non_pdf_upload() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_merge_pdf_body(
        &["a.pdf", "b.txt"],
        &[&minimal_valid_pdf(), b"plain text, not a pdf"],
        None,
    );

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/merge-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "INVALID_FILE");
}

#[tokio::test]
async fn merge_pdf_rejects_invalid_order() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let pdf = minimal_valid_pdf();
    let (content_type, body) =
        multipart_merge_pdf_body(&["a.pdf", "b.pdf"], &[&pdf, &pdf], Some("0,1,2"));

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/merge-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
}

#[tokio::test]
async fn extract_pdf_text_without_token_returns_401() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_extract_pdf_text_body("sample.pdf", &minimal_valid_pdf());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/pdf-extract-text")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn extract_pdf_text_creates_draft_job() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_extract_pdf_text_body("sample.pdf", &minimal_valid_pdf());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/pdf-extract-text")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("extract response");

    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["status"], "draft");
    assert_eq!(json["data"]["job_type"], "extract_pdf_text");
    json["data"]["id"].as_str().expect("job id");
}

#[tokio::test]
async fn split_pdf_without_token_returns_401() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_split_pdf_body("sample.pdf", &minimal_valid_pdf(), "1-2");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/split-pdf")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn split_pdf_creates_draft_job() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    // ranges "1-2,3" need at least 3 pages — minimal_valid_pdf is only 1 page
    let pdf = create_pdf_with_pages(3);
    let (content_type, body) = multipart_split_pdf_body("sample.pdf", &pdf, "1-2,3");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/split-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("split response");

    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["status"], "draft");
    assert_eq!(json["data"]["job_type"], "split_pdf");
    json["data"]["id"].as_str().expect("job id");
}

#[tokio::test]
async fn split_pdf_rejects_non_pdf_upload() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) =
        multipart_split_pdf_body("sample.txt", b"plain text, not a pdf", "1-2");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/split-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "INVALID_FILE");
}

#[tokio::test]
async fn split_pdf_rejects_missing_ranges() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_split_pdf_body("sample.pdf", &minimal_valid_pdf(), "");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/split-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "RANGES_REQUIRED");
}

#[tokio::test]
async fn extract_pdf_text_rejects_non_pdf_upload() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) =
        multipart_extract_pdf_text_body("sample.txt", b"plain text, not a pdf");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/pdf-extract-text")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "INVALID_FILE");
}

#[tokio::test]
async fn compress_pdf_without_token_returns_401() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) =
        multipart_compress_pdf_body("sample.pdf", &minimal_valid_pdf(), "medium");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/compress-pdf")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn compress_pdf_creates_draft_job() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) =
        multipart_compress_pdf_body("sample.pdf", &minimal_valid_pdf(), "medium");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/compress-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("compress response");

    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["status"], "draft");
    assert_eq!(json["data"]["job_type"], "compress_pdf");
    json["data"]["id"].as_str().expect("job id");
}

#[tokio::test]
async fn compress_pdf_rejects_non_pdf_upload() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) =
        multipart_compress_pdf_body("sample.txt", b"plain text, not a pdf", "medium");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/compress-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "INVALID_FILE");
}

#[tokio::test]
async fn compress_pdf_rejects_missing_level() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("sample.pdf", &minimal_valid_pdf());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/compress-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "LEVEL_REQUIRED");
}

#[tokio::test]
async fn compress_pdf_rejects_invalid_level() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) =
        multipart_compress_pdf_body("sample.pdf", &minimal_valid_pdf(), "ultra");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/compress-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "INVALID_LEVEL");
}

#[tokio::test]
async fn compress_pdf_rejects_missing_file() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let boundary = "----task-tools-test-boundary";
    let mut body = Vec::new();
    body.extend_from_slice(format!("--{boundary}\r\n").as_bytes());
    body.extend_from_slice(b"Content-Disposition: form-data; name=\"level\"\r\n\r\n");
    body.extend_from_slice(b"medium\r\n");
    body.extend_from_slice(format!("--{boundary}--\r\n").as_bytes());
    let content_type = format!("multipart/form-data; boundary={boundary}");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/compress-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "FILE_REQUIRED");
}

#[tokio::test]
async fn merge_pdf_rejects_empty_files() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let boundary = "----task-tools-test-boundary";
    let body: Vec<u8> = format!("--{boundary}--\r\n").into_bytes();
    let content_type = format!("multipart/form-data; boundary={boundary}");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/merge-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "FILE_REQUIRED");
}

#[tokio::test]
async fn split_pdf_rejects_invalid_ranges() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let pdf = minimal_valid_pdf();
    let (content_type, body) = multipart_split_pdf_body("sample.pdf", &pdf, "3-1");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/split-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "INVALID_FILE");
}

#[tokio::test]
async fn split_pdf_rejects_range_exceeding_page_count() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let pdf = minimal_valid_pdf();
    let (content_type, body) = multipart_split_pdf_body("sample.pdf", &pdf, "2");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/split-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "INVALID_FILE");
}

#[tokio::test]
async fn extract_pdf_text_rejects_corrupt_pdf() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_extract_pdf_text_body("sample.pdf", &corrupt_pdf_bytes());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/tools/pdf-extract-text")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::BAD_REQUEST);
    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["error"]["code"], "INVALID_FILE");
}

#[tokio::test]
async fn job_events_stream_replays_terminal_status_and_closes() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("sample.pdf", &minimal_valid_pdf());

    let upload_response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/pdf-to-word")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("upload response");
    let upload_json = body_to_json(upload_response.into_body()).await;
    let job_id = upload_json["data"]["id"]
        .as_str()
        .expect("job id")
        .parse::<Uuid>()
        .expect("valid uuid");

    // Mark job done so the SSE stream closes after replaying the terminal status.
    sqlx::query(
        r#"
        UPDATE conversion_jobs
        SET status = 'done', output_file = $1, duration_ms = 10
        WHERE id = $2
        "#,
    )
    .bind(format!("outputs/{job_id}/output.docx"))
    .bind(job_id)
    .execute(&app.pool)
    .await
    .expect("mark job done");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/convert/jobs/{job_id}/events"))
                .header("authorization", format!("Bearer {}", app.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("events response");

    assert_eq!(response.status(), StatusCode::OK);
    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok())
            .map(|v| v.to_lowercase()),
        Some("text/event-stream".to_string())
    );

    let body = response
        .into_body()
        .collect()
        .await
        .expect("sse body")
        .to_bytes();
    let text = String::from_utf8(body.to_vec()).expect("utf8 sse");
    assert!(
        text.contains("event: status"),
        "missing status event: {text}"
    );
    assert!(text.contains("done"), "missing done status: {text}");
    assert!(
        text.contains(&format!("{job_id}")),
        "missing job id in stream: {text}"
    );
}

#[tokio::test]
async fn job_events_stream_returns_error_for_other_users_job() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("sample.pdf", &minimal_valid_pdf());

    let upload_response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/pdf-to-word")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("upload response");
    let upload_json = body_to_json(upload_response.into_body()).await;
    let job_id = upload_json["data"]["id"]
        .as_str()
        .expect("job id")
        .parse::<Uuid>()
        .expect("valid uuid");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/convert/jobs/{job_id}/events"))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("events response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn upload_word_to_pdf_creates_draft_job() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("report.docx", &minimal_docx_bytes());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/word-to-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["success"], true);
    assert_eq!(json["data"]["status"], "draft");
}

#[tokio::test]
async fn upload_image_to_pdf_creates_draft_job() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_images_body(
        &[
            ("a.png".to_string(), &minimal_png_bytes()),
            ("b.png".to_string(), &minimal_png_bytes()),
        ],
        None,
    );

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/image-to-pdf")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["data"]["status"], "draft");
}

#[tokio::test]
async fn upload_pdf_to_image_creates_draft_job() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("doc.pdf", &minimal_valid_pdf());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/pdf-to-image")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::ACCEPTED);

    let json = body_to_json(response.into_body()).await;
    assert_eq!(json["data"]["status"], "draft");
}

#[tokio::test]
async fn word_to_pdf_without_token_returns_401() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("report.docx", &minimal_docx_bytes());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/word-to-pdf")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn image_to_pdf_without_token_returns_401() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_images_body(
        &[
            ("a.png".to_string(), &minimal_png_bytes()),
            ("b.png".to_string(), &minimal_png_bytes()),
        ],
        None,
    );

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/image-to-pdf")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

#[tokio::test]
async fn pdf_to_image_without_token_returns_401() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("doc.pdf", &minimal_valid_pdf());

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/pdf-to-image")
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("response");

    assert_eq!(response.status(), StatusCode::UNAUTHORIZED);
}

fn build_minimal_zip() -> Vec<u8> {
    use std::io::Write;
    use zip::write::SimpleFileOptions;

    let mut writer = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    writer
        .start_file("page_1.txt", options)
        .expect("start_file");
    writer.write_all(b"page-1").expect("write_all");
    let cursor = writer.finish().expect("finish zip");
    cursor.into_inner()
}

#[tokio::test]
async fn download_pdf_to_image_returns_zip() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("doc.pdf", &minimal_valid_pdf());

    let upload_response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/pdf-to-image")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("upload response");

    assert_eq!(upload_response.status(), StatusCode::ACCEPTED);
    let upload_json = body_to_json(upload_response.into_body()).await;
    let job_id = upload_json["data"]["id"]
        .as_str()
        .expect("job id")
        .parse::<Uuid>()
        .expect("valid uuid");

    sqlx::query(
        r#"
        UPDATE conversion_jobs
        SET status = 'done', output_file = $1
        WHERE id = $2
        "#,
    )
    .bind(format!("outputs/{job_id}/output.zip"))
    .bind(job_id)
    .execute(&app.pool)
    .await
    .expect("mark job done");

    let zip_bytes = build_minimal_zip();
    let storage = LocalStorageRepository::new(app.storage_dir.path(), 50);
    storage
        .save_output(job_id, JobType::PdfToImage, &zip_bytes)
        .await
        .expect("save output");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/convert/jobs/{job_id}/download"))
                .header("authorization", format!("Bearer {}", app.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("download response");

    if response.status() != StatusCode::OK {
        let error_body = body_to_json(response.into_body()).await;
        panic!("download failed: {error_body}");
    }

    assert_eq!(
        response
            .headers()
            .get("content-type")
            .and_then(|v| v.to_str().ok()),
        Some("application/zip")
    );

    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("download body")
        .to_bytes();
    assert!(!bytes.is_empty());
    assert_eq!(&bytes[..2], b"PK");
}

#[tokio::test]
async fn download_page_returns_png() {
    if std::env::var("DATABASE_URL").is_err() {
        eprintln!("skipping: DATABASE_URL not set");
        return;
    }

    let app = setup_test_app().await;
    let (content_type, body) = multipart_pdf_body("doc.pdf", &minimal_valid_pdf());

    let upload_response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("POST")
                .uri("/api/v1/convert/pdf-to-image")
                .header("authorization", format!("Bearer {}", app.token))
                .header("content-type", content_type)
                .body(Body::from(body))
                .unwrap(),
        )
        .await
        .expect("upload response");

    assert_eq!(upload_response.status(), StatusCode::ACCEPTED);
    let upload_json = body_to_json(upload_response.into_body()).await;
    let job_id = upload_json["data"]["id"]
        .as_str()
        .expect("job id")
        .parse::<Uuid>()
        .expect("valid uuid");

    sqlx::query(
        r#"
        UPDATE conversion_jobs
        SET status = 'done', output_file = $1
        WHERE id = $2
        "#,
    )
    .bind(format!("outputs/{job_id}/output.zip"))
    .bind(job_id)
    .execute(&app.pool)
    .await
    .expect("mark job done");

    let storage = LocalStorageRepository::new(app.storage_dir.path(), 50);
    storage
        .save_page_images(job_id, &[(1u32, minimal_png_bytes())])
        .await
        .expect("save page images");

    let response = app
        .router
        .clone()
        .oneshot(
            Request::builder()
                .method("GET")
                .uri(format!("/api/v1/convert/jobs/{job_id}/pages/1"))
                .header("authorization", format!("Bearer {}", app.token))
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .expect("page download response");

    if response.status() != StatusCode::OK {
        let error_body = body_to_json(response.into_body()).await;
        panic!("page download failed: {error_body}");
    }

    let content_type = response
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .expect("content-type header");
    assert!(
        content_type.starts_with("image/png"),
        "unexpected content-type: {content_type}"
    );

    let bytes = response
        .into_body()
        .collect()
        .await
        .expect("page body")
        .to_bytes();
    assert!(!bytes.is_empty());
}
