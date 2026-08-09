use task_tools::presentation::openapi::ApiDoc;
use utoipa::OpenApi;

#[test]
fn openapi_documents_all_conversion_and_activity_endpoints() {
    let doc = ApiDoc::openapi();
    let paths: Vec<String> = doc.paths.paths.keys().cloned().collect();

    let expected = [
        "/",
        "/openapi.json",
        "/api/v1/convert/pdf-to-word",
        "/api/v1/convert/word-to-pdf",
        "/api/v1/convert/image-to-pdf",
        "/api/v1/convert/pdf-to-image",
        "/api/v1/convert/jobs",
        "/api/v1/convert/jobs/{id}",
        "/api/v1/convert/jobs/{id}/confirm",
        "/api/v1/convert/jobs/{id}/download",
        "/api/v1/convert/jobs/{id}/events",
        "/api/v1/convert/jobs/{id}/pages/{page}",
        "/api/v1/tools/compress-pdf",
        "/api/v1/tools/merge-pdf",
        "/api/v1/tools/pdf-extract-text",
        "/api/v1/tools/split-pdf",
        "/api/v1/me/activity-logs",
    ];

    for endpoint in expected {
        assert!(
            paths.iter().any(|path| path == endpoint),
            "missing OpenAPI path: {endpoint}"
        );
    }

    let jobs_id = doc
        .paths
        .paths
        .get("/api/v1/convert/jobs/{id}")
        .expect("jobs/{id} path");
    assert!(jobs_id.delete.is_some(), "DELETE on jobs/{{id}} missing");
}

#[test]
fn openapi_documents_response_schemas_for_conversion_endpoints() {
    let doc = ApiDoc::openapi();
    let schemas = &doc.components.as_ref().expect("components").schemas;

    assert!(
        schemas.contains_key("ConversionJobResponse"),
        "ConversionJobResponse schema missing"
    );
    assert!(
        schemas.contains_key("ListJobsResponse"),
        "ListJobsResponse schema missing"
    );
}

#[test]
fn openapi_conversion_upload_endpoints_use_multipart() {
    let doc = ApiDoc::openapi();

    let upload_paths = [
        "/api/v1/convert/pdf-to-word",
        "/api/v1/convert/word-to-pdf",
        "/api/v1/convert/image-to-pdf",
        "/api/v1/convert/pdf-to-image",
    ];

    for path in upload_paths {
        let path_item = doc
            .paths
            .paths
            .get(path)
            .unwrap_or_else(|| panic!("expected path item for {path}"));
        let post = path_item.post.as_ref().expect("POST op");
        let request_body = post.request_body.as_ref().expect("request body");
        assert!(
            request_body.content.contains_key("multipart/form-data"),
            "expected multipart/form-data on {path}"
        );
    }
}

#[test]
fn openapi_list_jobs_documents_status_query_param() {
    let doc = ApiDoc::openapi();
    let list_jobs = doc
        .paths
        .paths
        .get("/api/v1/convert/jobs")
        .expect("list jobs path");
    let get = list_jobs.get.as_ref().expect("GET operation");
    let param_names: Vec<String> = get
        .parameters
        .iter()
        .flat_map(|group| group.iter())
        .map(|param| param.name.clone())
        .collect();

    assert!(
        param_names.iter().any(|name| name == "status"),
        "expected status query param in OpenAPI, got: {param_names:?}"
    );
}
