use std::path::PathBuf;

use async_trait::async_trait;
use aws_sdk_s3::error::ProvideErrorMetadata;
use aws_sdk_s3::operation::get_object::GetObjectOutput;
use aws_sdk_s3::presigning::PresigningConfig;
use aws_sdk_s3::Client;
use uuid::Uuid;

use crate::domain::conversion_job::JobType;
use crate::domain::storage::{StorageError, StorageRepository, StorageResult, StoredPaths};

/// S3-compatible (RustFS/MinIO/AWS S3) storage backend. Implements [`StorageRepository`]
/// and maps each logical path (input/output/page image) to an S3 object key.
///
/// Opsi B (ADR-0005 §4.4): the trait uses `PathBuf`, but S3 has no filesystem path — only an
/// object key (string). Here the `PathBuf` content is the S3 object key, NOT a filesystem path.
pub struct S3StorageRepository {
    client: Client,
    bucket: String,
    endpoint: String,
    public_url: Option<String>,
    max_upload_bytes: u64,
    presign_ttl: std::time::Duration,
}

impl S3StorageRepository {
    pub async fn new(
        endpoint: &str,
        region: &str,
        access_key: &str,
        secret_key: &str,
        bucket: &str,
        public_url: Option<&str>,
        max_upload_size_mb: u64,
        presign_ttl_secs: u64,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let cfg = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .endpoint_url(endpoint)
            .region(aws_sdk_s3::config::Region::new(region.to_owned()))
            .credentials_provider(aws_sdk_s3::config::Credentials::new(
                access_key,
                secret_key,
                None,
                None,
                "static",
            ))
            .load()
            .await;
        let config = aws_sdk_s3::config::Builder::from(&cfg)
            .force_path_style(true)
            .build();
        let client = Client::from_conf(config);
        Ok(Self {
            client,
            bucket: bucket.to_owned(),
            endpoint: endpoint.to_owned(),
            public_url: public_url.map(String::from),
            max_upload_bytes: max_upload_size_mb * 1024 * 1024,
            presign_ttl: std::time::Duration::from_secs(presign_ttl_secs),
        })
    }

    fn output_filename(job_type: JobType) -> String {
        format!("output.{}", job_type.output_extension())
    }

    fn check_size(&self, data: &[u8]) -> StorageResult<()> {
        let len = data.len() as u64;
        if len > self.max_upload_bytes {
            return Err(StorageError::FileTooLarge {
                max_mb: self.max_upload_bytes / (1024 * 1024),
                actual_bytes: len,
            });
        }
        Ok(())
    }

    async fn put_object(&self, key: &str, data: &[u8], content_type: &str) -> StorageResult<()> {
        self.client
            .put_object()
            .bucket(&self.bucket)
            .key(key)
            .body(data.to_vec().into())
            .content_type(content_type)
            .send()
            .await
            .map_err(|e| StorageError::Io(e.to_string()))?;
        Ok(())
    }

    async fn get_object(&self, key: &str) -> StorageResult<Vec<u8>> {
        let resp = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(|e| {
                let is_not_found = e
                    .as_service_error()
                    .map(|se| se.code() == Some("NoSuchKey") || se.code() == Some("NotFound"))
                    .unwrap_or(false);
                if is_not_found {
                    StorageError::NotFound
                } else {
                    StorageError::Io(e.to_string())
                }
            })?;
        Ok(Self::response_body_to_bytes(resp).await?)
    }

    /// Convert a `GetObjectOutput` body stream into `Vec<u8>`.
    async fn response_body_to_bytes(resp: GetObjectOutput) -> StorageResult<Vec<u8>> {
        let bytes = resp
            .body
            .collect()
            .await
            .map_err(|e| StorageError::Io(e.to_string()))?
            .into_bytes();
        Ok(bytes.to_vec())
    }

    /// Replace the endpoint base of a presigned URL with `public_url`, when set.
    /// Used when RustFS is behind a reverse-proxy/CDN reachable from the client.
    fn apply_public_url(&self, url: String) -> String {
        match &self.public_url {
            Some(base) => {
                let endpoint = self.endpoint.trim_end_matches('/');
                url.replace(endpoint, base.trim_end_matches('/'))
            }
            None => url,
        }
    }
}

#[async_trait]
impl StorageRepository for S3StorageRepository {
    // Key scheme is IDENTICAL to LocalStorageRepository's relative path scheme:
    // the S3 key == the local relative path string. See local_storage_repository.rs.

    fn input_relative_path(&self, user_id: Uuid, job_id: Uuid, extension: &str) -> String {
        format!("uploads/{}/{}/input.{}", user_id, job_id, extension)
    }

    fn output_relative_path(&self, job_id: Uuid, job_type: JobType) -> String {
        format!("outputs/{}/{}", job_id, Self::output_filename(job_type))
    }

    fn image_dir_relative_path(&self, user_id: Uuid, job_id: Uuid) -> String {
        format!("uploads/{}/{}/images/", user_id, job_id)
    }

    fn pdf_dir_relative_path(&self, user_id: Uuid, job_id: Uuid) -> String {
        format!("uploads/{}/{}/pdfs/", user_id, job_id)
    }

    async fn ensure_layout(&self) -> StorageResult<()> {
        // Best-effort: create the bucket if it doesn't exist. RustFS/MinIO may auto-create
        // depending on config; ignore AlreadyExists / BucketAlreadyOwnedByYou responses.
        match self.client.create_bucket().bucket(&self.bucket).send().await {
            Ok(_) => {}
            Err(e) => {
                let already_exists = e
                    .as_service_error()
                    .map(|s| {
                        s.is_bucket_already_owned_by_you()
                            || s.is_bucket_already_exists()
                            || matches!(
                                s.code(),
                                Some("BucketAlreadyOwnedByYou") | Some("BucketAlreadyExists")
                            )
                    })
                    .unwrap_or(false);
                if !already_exists {
                    log::warn!(
                        "S3 create_bucket for {} failed (continuing): {}",
                        self.bucket,
                        e
                    );
                }
            }
        }
        Ok(())
    }

    async fn save_input(
        &self,
        user_id: Uuid,
        job_id: Uuid,
        job_type: JobType,
        extension: &str,
        data: &[u8],
    ) -> StorageResult<StoredPaths> {
        self.check_size(data)?;
        let input_key = self.input_relative_path(user_id, job_id, extension);
        let output_key = self.output_relative_path(job_id, job_type);
        self.put_object(&input_key, data, "application/octet-stream")
            .await?;
        // Opsi B: PathBuf holds the S3 object key string, NOT a filesystem path.
        Ok(StoredPaths {
            input: PathBuf::from(input_key),
            output: PathBuf::from(output_key),
        })
    }

    async fn save_image_input(
        &self,
        user_id: Uuid,
        job_id: Uuid,
        index: usize,
        extension: &str,
        data: &[u8],
    ) -> StorageResult<()> {
        self.check_size(data)?;
        let key = format!(
            "uploads/{}/{}/images/page_{:03}.{}",
            user_id, job_id, index, extension
        );
        self.put_object(&key, data, "application/octet-stream").await
    }

    async fn save_pdf_input(
        &self,
        user_id: Uuid,
        job_id: Uuid,
        index: usize,
        data: &[u8],
    ) -> StorageResult<()> {
        self.check_size(data)?;
        let key = format!("uploads/{}/{}/pdfs/input_{:03}.pdf", user_id, job_id, index);
        self.put_object(&key, data, "application/pdf").await
    }

    async fn save_output(
        &self,
        job_id: Uuid,
        job_type: JobType,
        data: &[u8],
    ) -> StorageResult<PathBuf> {
        self.check_size(data)?;
        let key = self.output_relative_path(job_id, job_type);
        self.put_object(
            &key,
            data,
            crate::application::conversion::storage_content_type_for(job_type),
        )
        .await?;
        // Opsi B: PathBuf holds the S3 object key string, NOT a filesystem path.
        Ok(PathBuf::from(key))
    }

    async fn read_input(
        &self,
        user_id: Uuid,
        job_id: Uuid,
        extension: &str,
    ) -> StorageResult<Vec<u8>> {
        let key = self.input_relative_path(user_id, job_id, extension);
        self.get_object(&key).await
    }

    async fn read_output(&self, job_id: Uuid, job_type: JobType) -> StorageResult<Vec<u8>> {
        let key = self.output_relative_path(job_id, job_type);
        self.get_object(&key).await
    }

    async fn read_pdf_inputs(&self, user_id: Uuid, job_id: Uuid) -> StorageResult<Vec<Vec<u8>>> {
        let prefix = format!("uploads/{}/{}/pdfs/", user_id, job_id);
        // Use the paginator so we reliably collect all keys under the prefix (auto-paginates).
        let paginator = self
            .client
            .list_objects_v2()
            .bucket(&self.bucket)
            .prefix(&prefix)
            .into_paginator();
        let mut keys: Vec<String> = Vec::new();
        let mut pages = paginator.send();
        while let Some(page_result) = pages.next().await {
            let page = page_result.map_err(|e| StorageError::Io(e.to_string()))?;
            for obj in page.contents.unwrap_or_default() {
                if let Some(key) = obj.key() {
                    if key.ends_with(".pdf") {
                        keys.push(key.to_string());
                    }
                }
            }
        }
        // Sorting by key sorts by `input_{:03}.pdf` sequence order.
        keys.sort();

        let mut inputs = Vec::with_capacity(keys.len());
        for key in keys {
            inputs.push(self.get_object(&key).await?);
        }
        Ok(inputs)
    }

    async fn delete_job_files(&self, user_id: Uuid, job_id: Uuid) -> StorageResult<()> {
        for prefix in [
            format!("uploads/{}/{}/", user_id, job_id),
            format!("outputs/{}/", job_id),
        ] {
            let mut cont: Option<String> = None;
            loop {
                let list = self
                    .client
                    .list_objects_v2()
                    .bucket(&self.bucket)
                    .prefix(&prefix)
                    .set_continuation_token(cont.take())
                    .send()
                    .await
                    .map_err(|e| StorageError::Io(e.to_string()))?;
                let keys: Vec<String> = list
                    .contents
                    .unwrap_or_default()
                    .into_iter()
                    .filter_map(|o| o.key().map(|k| k.to_string()))
                    .collect();
                if keys.is_empty() {
                    break;
                }
                let objects = keys
                    .into_iter()
                    .map(|k| {
                        aws_sdk_s3::types::ObjectIdentifier::builder()
                            .key(k)
                            .build()
                    })
                    .collect::<std::result::Result<Vec<_>, _>>()
                    .map_err(|e| StorageError::Io(e.to_string()))?;
                let delete = aws_sdk_s3::types::Delete::builder()
                    .set_objects(Some(objects))
                    .build()
                    .map_err(|e| StorageError::Io(e.to_string()))?;
                self.client
                    .delete_objects()
                    .bucket(&self.bucket)
                    .delete(delete)
                    .send()
                    .await
                    .map_err(|e| StorageError::Io(e.to_string()))?;
                if list.is_truncated.unwrap_or(false) {
                    cont = list.next_continuation_token;
                } else {
                    break;
                }
            }
        }
        Ok(())
    }

    async fn save_page_images(&self, job_id: Uuid, pages: &[(u32, Vec<u8>)]) -> StorageResult<()> {
        for (page_num, data) in pages {
            let key = format!("outputs/{}/pages/page_{:03}.png", job_id, page_num);
            self.put_object(&key, data, "image/png").await?;
        }
        Ok(())
    }

    async fn read_page_image(&self, job_id: Uuid, page: u32) -> StorageResult<Vec<u8>> {
        let key = format!("outputs/{}/pages/page_{:03}.png", job_id, page);
        self.get_object(&key).await
    }

    async fn presigned_download_url(
        &self,
        key: &str,
        ttl_secs: u64,
    ) -> StorageResult<Option<String>> {
        let expires_in = if ttl_secs == 0 {
            // Caller passed 0: fall back to the TTL configured at construction
            // (`presign_ttl`, from `S3_PRESIGN_TTL_SECS`).
            self.presign_ttl
        } else {
            std::time::Duration::from_secs(ttl_secs)
        };
        let presign = PresigningConfig::expires_in(expires_in)
            .map_err(|e| StorageError::Io(e.to_string()))?;
        let url = self
            .client
            .get_object()
            .bucket(&self.bucket)
            .key(key)
            .presigned(presign)
            .await
            .map_err(|e| StorageError::Io(e.to_string()))?
            .uri()
            .to_string();
        Ok(Some(self.apply_public_url(url)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use futures_util::FutureExt;

    /// Build a repo without hitting the network — `apply_public_url` only reads
    /// `self.endpoint` and `self.public_url`, so a dummy client is fine.
    fn make_test_repo(endpoint: &str, public_url: Option<&str>) -> S3StorageRepository {
        let cfg = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .endpoint_url(endpoint)
            .region(aws_sdk_s3::config::Region::new("us-east-1"))
            .credentials_provider(aws_sdk_s3::config::Credentials::new(
                "test",
                "test",
                None,
                None,
                "static",
            ))
            .load()
            .now_or_never()
            .expect("load() should not require network for static creds");
        let config = aws_sdk_s3::config::Builder::from(&cfg)
            .force_path_style(true)
            .build();
        let client = Client::from_conf(config);
        S3StorageRepository {
            client,
            bucket: "test-bucket".to_string(),
            endpoint: endpoint.to_string(),
            public_url: public_url.map(String::from),
            max_upload_bytes: 10 * 1024 * 1024,
            presign_ttl: std::time::Duration::from_secs(300),
        }
    }

    #[test]
    fn test_key_scheme_matches_local() {
        let user_id = Uuid::new_v4();
        let job_id = Uuid::new_v4();
        let repo = make_test_repo("http://localhost:9000", None);
        let input_key = repo.input_relative_path(user_id, job_id, "pdf");
        assert_eq!(input_key, format!("uploads/{}/{}/input.pdf", user_id, job_id));
        let output_key = repo.output_relative_path(job_id, JobType::PdfToWord);
        assert_eq!(output_key, format!("outputs/{}/output.docx", job_id));
    }

    #[test]
    fn test_apply_public_url_without_public_url() {
        let repo = make_test_repo("http://localhost:9000", None);
        let url = "http://localhost:9000/test-bucket/key".to_string();
        assert_eq!(repo.apply_public_url(url.clone()), url);
    }

    #[test]
    fn test_apply_public_url_with_public_url() {
        let repo = make_test_repo("http://localhost:9000", Some("https://cdn.example.com"));
        let url = "http://localhost:9000/test-bucket/key".to_string();
        let result = repo.apply_public_url(url);
        assert_eq!(result, "https://cdn.example.com/test-bucket/key");
    }
}
