use serde::Deserialize;
use validator::Validate;

fn default_port() -> u16 {
    3000
}

fn parse_env_var<T>(key: &str) -> Option<T>
where
    T: std::str::FromStr,
{
    std::env::var(key).ok().and_then(|v| v.parse().ok())
}

#[derive(Debug, Deserialize, Validate)]
pub struct Config {
    #[validate(range(min = 1024, max = 65535))]
    pub port: u16,

    #[validate(url)]
    #[validate(length(min = 1, message = "DATABASE_URL is required"))]
    pub database_url: String,

    #[validate(length(min = 32, message = "JWT_SECRET must be at least 32 characters"))]
    pub jwt_secret: String,

    #[validate(range(min = 1, message = "JWT_EXPIRES_IN must be at least 1 second"))]
    pub jwt_expires_in: u64,

    #[validate(length(min = 1, message = "UNOSERVER_HOST is required"))]
    pub uno_server_host: String,

    #[validate(range(min = 1024, max = 65535))]
    pub uno_server_port: u16,

    #[validate(range(min = 1, message = "UNOSERVER_TIMEOUT_SECS must be at least 1 second"))]
    pub uno_server_timeout_secs: u64,

    #[validate(length(min = 1, message = "STORAGE_BASE_PATH is required"))]
    pub storage_base_path: String,

    // --- MVP4 Storage Cloud (ADR-0005) ---
    /// Storage backend: "local" (dev) or "s3" (prod, RustFS/MinIO/AWS).
    pub storage_backend: String,
    pub s3_endpoint: String,
    pub s3_region: String,
    pub s3_access_key_id: String,
    pub s3_secret_access_key: String,
    pub s3_bucket: String,
    pub s3_public_url: Option<String>,
    #[validate(range(min = 60, max = 86400))]
    pub s3_presign_ttl_secs: u64,

    #[validate(range(min = 1, message = "MAX_UPLOAD_SIZE_MB must be at least 1 MB"))]
    pub max_upload_size_mb: u64,

    #[validate(range(min = 1, message = "FILE_TTL_HOURS must be at least 1 hour"))]
    pub file_ttl_hours: u64,

    // --- MVP4 File Cleanup (ADR-0004) ---
    #[validate(range(min = 1, message = "DRAFT_TTL_HOURS must be at least 1 hour"))]
    pub draft_ttl_hours: u64,
    #[validate(range(min = 60, max = 86400, message = "CLEANUP_INTERVAL_SECS must be 60..86400"))]
    pub cleanup_interval_secs: u64,

    #[validate(length(min = 1, message = "GS_BINARY_PATH is required"))]
    pub gs_binary_path: String,

    #[validate(range(min = 1, message = "GS_TIMEOUT_SECS must be at least 1 second"))]
    pub gs_timeout_secs: u64,

    #[validate(range(min = 100, max = 60000))]
    pub worker_poll_interval_ms: u64,

    #[validate(range(min = 10, max = 3600))]
    pub worker_stale_job_threshold_secs: u64,

    #[validate(range(min = 1, max = 32))]
    pub worker_concurrency: u32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            port: default_port(),
            database_url: "".to_string(),
            jwt_secret: "".to_string(),
            jwt_expires_in: 86400,
            uno_server_host: "127.0.0.1".to_string(),
            uno_server_port: 2003,
            uno_server_timeout_secs: 60,
            storage_base_path: "storage".to_string(),
            storage_backend: "local".to_string(),
            s3_endpoint: String::new(),
            s3_region: "us-east-1".to_string(),
            s3_access_key_id: String::new(),
            s3_secret_access_key: String::new(),
            s3_bucket: String::new(),
            s3_public_url: None,
            s3_presign_ttl_secs: 300,
            max_upload_size_mb: 10,
            file_ttl_hours: 24,
            draft_ttl_hours: 1,
            cleanup_interval_secs: 3600,
            gs_binary_path: "gs".to_string(),
            gs_timeout_secs: 60,
            worker_poll_interval_ms: 1000,
            worker_stale_job_threshold_secs: 120,
            worker_concurrency: 1,
        }
    }
}

impl Config {
    pub fn from_env() -> Result<Self, validator::ValidationErrors> {
        dotenvy::dotenv().ok();
        env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("info")).init();

        let config = Self {
            port: parse_env_var("PORT").unwrap_or_else(default_port),
            database_url: parse_env_var("DATABASE_URL").unwrap_or_default(),
            jwt_secret: parse_env_var("JWT_SECRET").unwrap_or_default(),
            jwt_expires_in: parse_env_var("JWT_EXPIRES_IN").unwrap_or_default(),
            uno_server_host: parse_env_var("UNOSERVER_HOST").unwrap_or_default(),
            uno_server_port: parse_env_var("UNOSERVER_PORT").unwrap_or_default(),
            uno_server_timeout_secs: parse_env_var("UNOSERVER_TIMEOUT_SECS").unwrap_or_default(),
            storage_base_path: parse_env_var("STORAGE_BASE_PATH").unwrap_or_default(),
            storage_backend: parse_env_var("STORAGE_BACKEND").unwrap_or_else(|| "local".to_string()),
            s3_endpoint: parse_env_var("S3_ENDPOINT").unwrap_or_default(),
            s3_region: parse_env_var("S3_REGION").unwrap_or_else(|| "us-east-1".to_string()),
            s3_access_key_id: parse_env_var("S3_ACCESS_KEY_ID").unwrap_or_default(),
            s3_secret_access_key: parse_env_var("S3_SECRET_ACCESS_KEY").unwrap_or_default(),
            s3_bucket: parse_env_var("S3_BUCKET").unwrap_or_default(),
            s3_public_url: parse_env_var::<String>("S3_PUBLIC_URL").filter(|s| !s.is_empty()),
            s3_presign_ttl_secs: parse_env_var("S3_PRESIGN_TTL_SECS").unwrap_or(300),
            max_upload_size_mb: parse_env_var("MAX_UPLOAD_SIZE_MB").unwrap_or_default(),
            file_ttl_hours: parse_env_var("FILE_TTL_HOURS").unwrap_or_default(),
            draft_ttl_hours: parse_env_var("DRAFT_TTL_HOURS").unwrap_or(1),
            cleanup_interval_secs: parse_env_var("CLEANUP_INTERVAL_SECS").unwrap_or(3600),
            gs_binary_path: parse_env_var("GS_BINARY_PATH").unwrap_or_else(|| "gs".to_string()),
            gs_timeout_secs: parse_env_var("GS_TIMEOUT_SECS").unwrap_or(60),
            worker_poll_interval_ms: parse_env_var("WORKER_POLL_INTERVAL_MS").unwrap_or(1000),
            worker_stale_job_threshold_secs: parse_env_var("WORKER_STALE_JOB_THRESHOLD_SECS")
                .unwrap_or(120),
            worker_concurrency: parse_env_var("WORKER_CONCURRENCY").unwrap_or(1),
        };
        config.validate()?;
        config.validate_s3_backend()?;
        Ok(config)
    }

    /// Fail-fast ketika `STORAGE_BACKEND=s3` tapi salah satu field S3 (endpoint,
    /// access key, secret, bucket) kosong. Tanpa ini, error baru muncul saat
    /// `S3StorageRepository::new` dipanggil — lebih jauh dari sumber masalah.
    /// Dipanggil setelah `validate()` di `from_env`.
    fn validate_s3_backend(&self) -> Result<(), validator::ValidationErrors> {
        if self.storage_backend != "s3" {
            return Ok(());
        }
        let mut errors = validator::ValidationErrors::new();
        if self.s3_endpoint.is_empty() {
            errors.add("s3_endpoint", validator::ValidationError::new("S3_ENDPOINT is required when STORAGE_BACKEND=s3"));
        }
        if self.s3_access_key_id.is_empty() {
            errors.add("s3_access_key_id", validator::ValidationError::new("S3_ACCESS_KEY_ID is required when STORAGE_BACKEND=s3"));
        }
        if self.s3_secret_access_key.is_empty() {
            errors.add("s3_secret_access_key", validator::ValidationError::new("S3_SECRET_ACCESS_KEY is required when STORAGE_BACKEND=s3"));
        }
        if self.s3_bucket.is_empty() {
            errors.add("s3_bucket", validator::ValidationError::new("S3_BUCKET is required when STORAGE_BACKEND=s3"));
        }
        if errors.is_empty() {
            Ok(())
        } else {
            Err(errors)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Helper: build a Config with valid non-S3 fields, only the S3/backend fields
    /// are varied per test.
    fn base_config() -> Config {
        Config {
            port: 3000,
            database_url: "postgres://x".into(),
            jwt_secret: "a".repeat(32),
            jwt_expires_in: 3600,
            uno_server_host: "127.0.0.1".into(),
            uno_server_port: 2003,
            uno_server_timeout_secs: 60,
            storage_base_path: "storage".into(),
            storage_backend: "local".into(),
            s3_endpoint: String::new(),
            s3_region: "us-east-1".into(),
            s3_access_key_id: String::new(),
            s3_secret_access_key: String::new(),
            s3_bucket: String::new(),
            s3_public_url: None,
            s3_presign_ttl_secs: 300,
            max_upload_size_mb: 10,
            file_ttl_hours: 24,
            draft_ttl_hours: 1,
            cleanup_interval_secs: 3600,
            gs_binary_path: "gs".into(),
            gs_timeout_secs: 60,
            worker_poll_interval_ms: 1000,
            worker_stale_job_threshold_secs: 120,
            worker_concurrency: 1,
        }
    }

    #[test]
    fn validate_s3_backend_skips_when_local() {
        // local backend should never require S3 fields, even when all empty.
        let mut cfg = base_config();
        cfg.storage_backend = "local".into();
        assert!(cfg.validate_s3_backend().is_ok());
    }

    #[test]
    fn validate_s3_backend_skips_when_unknown() {
        // Unknown backend values are handled elsewhere; S3 validation is a no-op.
        let mut cfg = base_config();
        cfg.storage_backend = "gcs".into();
        assert!(cfg.validate_s3_backend().is_ok());
    }

    #[test]
    fn validate_s3_backend_errors_when_s3_and_fields_empty() {
        let mut cfg = base_config();
        cfg.storage_backend = "s3".into();
        // All four required S3 fields empty → should collect all four errors.
        let errors = cfg.validate_s3_backend().expect_err("should fail");
        let errs = errors.field_errors();
        assert!(errs.contains_key("s3_endpoint"), "missing s3_endpoint");
        assert!(errs.contains_key("s3_access_key_id"), "missing s3_access_key_id");
        assert!(errs.contains_key("s3_secret_access_key"), "missing s3_secret_access_key");
        assert!(errs.contains_key("s3_bucket"), "missing s3_bucket");
    }

    #[test]
    fn validate_s3_backend_passes_when_s3_and_all_fields_set() {
        let mut cfg = base_config();
        cfg.storage_backend = "s3".into();
        cfg.s3_endpoint = "http://localhost:9000".into();
        cfg.s3_access_key_id = "minioadmin".into();
        cfg.s3_secret_access_key = "minioadmin".into();
        cfg.s3_bucket = "task-tools".into();
        assert!(cfg.validate_s3_backend().is_ok());
    }

    #[test]
    fn validate_s3_backend_errors_only_missing_fields() {
        // Only bucket set, the other three empty → exactly three errors.
        let mut cfg = base_config();
        cfg.storage_backend = "s3".into();
        cfg.s3_bucket = "task-tools".into();
        let errors = cfg.validate_s3_backend().expect_err("should fail");
        let errs = errors.field_errors();
        assert!(errs.contains_key("s3_endpoint"));
        assert!(errs.contains_key("s3_access_key_id"));
        assert!(errs.contains_key("s3_secret_access_key"));
        assert!(!errs.contains_key("s3_bucket"), "bucket was set, should not error");
    }
}
