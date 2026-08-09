# Spesifikasi Implementasi: File Cleanup + S3-Compatible Storage (MVP 4)

> **Status**: Blueprint untuk handoff ke agent executor.
> **Tanggal**: 2026-08-08.
> **Referensi ADR**: ADR-0004 (File Cleanup), ADR-0005 (S3/RustFS Storage).
> **Tujuan**: (1) Periodic cleanup file lama + draft stale, (2) Migrasi storage ke
> S3-compatible (RustFS) dengan hybrid download (presigned + proxy fallback).

---

## 0. Status quo (yang akan diubah)

### 0.1 Storage saat ini

- `src/domain/storage.rs` — trait `StorageRepository` dengan 16 method. **Well-designed**,
  semua consumer lewat trait ini.
- `src/infrastructure/local_storage_repository.rs` — satu-satunya impl. Local FS.
- Path scheme: `uploads/{user_id}/{job_id}/input.{ext}`, `outputs/{job_id}/output.{ext}`,
  `outputs/{job_id}/pages/page_{:03}.png`, `uploads/{user_id}/{job_id}/pdfs/input_{:03}.pdf`,
  `uploads/{user_id}/{job_id}/images/page_{:03}.{ext}`.
- `FILE_TTL_HOURS` config ada (`env.rs:45-46`) tapi **tidak dipakai di mana pun**.
- Download handler (`handlers/conversion.rs:368,516`) stream bytes dari storage ke client.

### 0.2 Cleanup saat ini

**Tidak ada.** Tidak ada background task, tidak ada endpoint admin. File menumpuk tanpa
batas. `FILE_TTL_HOURS` dead config.

---

## 1. Arsitektur

```
┌─────────────────────────────────────────────────────────────┐
│                     task-tools process                       │
│                                                              │
│  ┌──────────────┐   ┌──────────────────┐  ┌───────────────┐ │
│  │ Axum handlers│   │ JobQueueWorker   │  │FileCleanupTask│ │
│  │  /download   │   │ (ADR-0003)       │  │ (ADR-0004)    │ │
│  │  /upload     │   │ save/read via    │  │ query DB TTL  │ │
│  │              │   │ StorageRepository│  │ delete files  │ │
│  └──────┬───────┘   └────────┬─────────┘  └───────┬───────┘ │
│         │                    │                     │         │
│         ▼                    ▼                     ▼         │
│  ┌──────────────────────────────────────────────────────┐   │
│  │           StorageRepository (trait)                  │   │
│  │  save_input / read_output / delete_job_files / ...   │   │
│  └──────────────┬───────────────────┬───────────────────┘   │
│                 │                   │                        │
│       STORAGE_BACKEND=local   STORAGE_BACKEND=s3            │
│                 ▼                   ▼                        │
│  ┌─────────────────────┐  ┌──────────────────────┐          │
│  │ LocalStorageRepo    │  │ S3StorageRepository  │          │
│  │ (tokio::fs)         │  │ (aws-sdk-s3)         │          │
│  │ dev                 │  │ prod                 │          │
│  └─────────────────────┘  └──────────┬───────────┘          │
│                                      │                       │
└──────────────────────────────────────┼───────────────────────┘
                                       │
                            ┌──────────▼──────────┐
                            │   RustFS / MinIO    │
                            │   (S3-compatible)   │
                            └─────────────────────┘
```

**Key insight**: karena semua operasi storage sudah lewat trait `StorageRepository`,
mengganti backend = **tambah 1 impl baru + ganti wiring di `lib.rs`**. Consumer (handler,
worker, cleanup task) tidak berubah. Ini membayar utang abstraction yang sudah dibangun.

---

## 2. Komponen baru & yang diubah

### 2.1 File BARU

| File | Isi |
|---|---|
| `src/application/file_cleanup.rs` | `FileCleanupTask` — periodic cleanup background task |
| `src/infrastructure/s3_storage_repository.rs` | `S3StorageRepository` — impl trait untuk S3/RustFS |
| `src/presentation/dto/storage.rs` (opsional) | DTO `DownloadResponse` kalau perlu (untuk JSON mode, kalau tidak pakai 302) |

### 2.2 File UBAH

| File | Perubahan |
|---|---|
| `Cargo.toml` | Tambah `aws-sdk-s3`, `aws-config` |
| `src/domain/storage.rs` | (Mungkin) tambah method `presigned_download_url(job_id, key) -> Option<String>` ke trait — untuk hybrid download. Atau method ini di impl saja (lihat §4.2) |
| `src/config/env.rs` | Tambah: `storage_backend`, `s3_endpoint`, `s3_region`, `s3_access_key_id`, `s3_secret_access_key`, `s3_bucket`, `s3_public_url`, `s3_presign_ttl_secs`, `draft_ttl_hours`, `cleanup_interval_secs` |
| `src/infrastructure/mod.rs` | Daftarkan `s3_storage_repository` |
| `src/application/mod.rs` | Daftarkan `file_cleanup` |
| `src/lib.rs` | (1) Wire storage backend berdasarkan `storage_backend` config, (2) spawn `FileCleanupTask` di startup |
| `src/presentation/handlers/conversion.rs` | `download_job` & `download_job_page`: hybrid mode — presigned URL redirect kalau S3, proxy stream kalau local/fallback |
| `src/application/conversion.rs` | `download_converted_file` / `download_page`: bila S3, return presigned URL info bukan bytes |
| `migrations/` | Tidak perlu (cleanup query pakai kolom `updated_at`/`status` yang sudah ada) |
| `.env.example` | Dokumentasikan env baru |

---

## 3. Detail implementasi: File Cleanup (ADR-0004)

### 3.1 `FileCleanupTask`

File baru `src/application/file_cleanup.rs`:

```rust
use std::sync::Arc;
use std::time::Duration;
use sqlx::PgPool;
use uuid::Uuid;

use crate::domain::storage::StorageRepository;

pub struct FileCleanupTask {
    pool: PgPool,
    storage: Arc<dyn StorageRepository>,
    file_ttl: Duration,       // default 24h
    draft_ttl: Duration,      // default 1h
    interval: Duration,       // default 1h
}

impl FileCleanupTask {
    pub fn new(pool: PgPool, storage: Arc<dyn StorageRepository>,
               file_ttl_hours: u64, draft_ttl_hours: u64, interval_secs: u64) -> Self {
        Self {
            pool,
            storage,
            file_ttl: Duration::from_secs(file_ttl_hours * 3600),
            draft_ttl: Duration::from_secs(draft_ttl_hours * 3600),
            interval: Duration::from_secs(interval_secs),
        }
    }

    /// Run loop forever. Spawn di startup.
    pub async fn run(self) {
        log::info!("FileCleanupTask started, interval={:?}, file_ttl={:?}, draft_ttl={:?}",
            self.interval, self.file_ttl, self.draft_ttl);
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

        // 1. Job terminal yang sudah lama (done/failed, updated_at < NOW - file_ttl)
        let old_jobs: Vec<(Uuid, Uuid)> = sqlx::query_as(
            r#"SELECT id, user_id FROM conversion_jobs
               WHERE status IN ('done','failed')
                 AND updated_at < NOW() - ($1 || ' hours')::interval"#,
        )
        .bind(file_hours.to_string())
        .fetch_all(&self.pool)
        .await?;

        // 2. Draft stale (status='draft', updated_at < NOW - draft_ttl)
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
            // Hapus file storage dulu (best-effort).
            if let Err(e) = self.storage.delete_job_files(*user_id, *job_id).await {
                log::warn!("Cleanup: failed to delete files for job {}: {:?}", job_id, e);
                // Lanjut tetap hapus row DB (file orphan lebih baik daripada row nyangkut).
            } else {
                deleted_files += 1;
            }
            // Hapus row DB.
            let res = sqlx::query!("DELETE FROM conversion_jobs WHERE id = $1", job_id)
                .execute(&self.pool).await;
            match res {
                Ok(r) => deleted_rows += r.rows_affected(),
                Err(e) => log::warn!("Cleanup: failed to delete row for job {}: {}", job_id, e),
            }
        }

        log::info!(
            "FileCleanupTask: {} old jobs, {} stale drafts processed. files_deleted={}, rows_deleted={}",
            old_jobs.len(), stale_drafts.len(), deleted_files, deleted_rows
        );
        Ok(())
    }
}
```

### 3.2 Config

`src/config/env.rs` — tambah field:
```rust
#[validate(range(min = 1, message = "DRAFT_TTL_HOURS must be at least 1 hour"))]
pub draft_ttl_hours: u64,           // default 1

#[validate(range(min = 60, max = 86400, message = "CLEANUP_INTERVAL_SECS must be 60..86400"))]
pub cleanup_interval_secs: u64,     // default 3600
```

Default di `impl Default`:
```rust
draft_ttl_hours: 1,
cleanup_interval_secs: 3600,
```

`.env.example`:
```
FILE_TTL_HOURS=24              # hapus file job terminal setelah 24 jam
DRAFT_TTL_HOURS=1              # hapus draft stale setelah 1 jam
CLEANUP_INTERVAL_SECS=3600     # cleanup tiap 1 jam
```

### 3.3 Wiring di `lib.rs`

Tambahkan setelah spawn worker & stale reclaimer:
```rust
let cleanup_task = FileCleanupTask::new(
    pool.clone(),
    Arc::clone(&storage),
    config.file_ttl_hours,
    config.draft_ttl_hours,
    config.cleanup_interval_secs,
);
tokio::spawn(cleanup_task.run());
```

### 3.4 Test

Unit test `file_cleanup.rs`:
- Test query SQL dengan mock DB (atau skip kalau no `DATABASE_URL` — sama pola integration test lain).
- Test logika: job terminal baru (< TTL) tidak terhapus, job lama (> TTL) terhapus.
- Test draft stale: draft baru aman, draft lama terhapus.
- Test job `processing`/`queued` tidak terhapus (tidak ada di query).

---

## 4. Detail implementasi: S3 Storage (ADR-0005)

### 4.1 Dependency

`Cargo.toml`:
```toml
aws-config = { version = "1", features = ["behavior-version-latest"] }
aws-sdk-s3 = "1"
```

> **Catatan**: `aws-sdk-s3` cukup besar (menambah build time). Alternatif lebih ringan:
> `rust-s3` crate. Tapi `aws-sdk-s3` paling mature + presigning native. Rekomendasi: aws-sdk-s3.

### 4.2 Trait extension — presigned URL

Ada dua pilihan desain untuk presigned URL:

**Opsi A — method baru di trait `StorageRepository`**:
```rust
async fn presigned_download_url(&self, key: &str, ttl_secs: u64) -> StorageResult<Option<String>>;
```
Impl local return `Ok(None)` (tidak support presign). Impl S3 return URL. Handler cek
`if let Some(url) = ... { redirect } else { proxy }`.

**Opsi B — downcast / config check di handler** (kurang clean).

**Rekomendasi: Opsi A.** Tambah method ke trait, local impl return None, S3 impl return URL.
Handler logic:
```rust
let key = storage.output_relative_path(job.id, job.job_type);
match storage.presigned_download_url(&key, 300).await {
    Ok(Some(url)) => return Redirect::to(&url),  // 302
    _ => { /* fallback: proxy stream bytes */ }
}
```

### 4.3 `S3StorageRepository`

File baru `src/infrastructure/s3_storage_repository.rs`:

```rust
use std::sync::Arc;
use aws_sdk_s3::Client;
use aws_sdk_s3::presigning::PresigningConfig;
use std::time::Duration;
use uuid::Uuid;
use async_trait::async_trait;

use crate::domain::conversion_job::JobType;
use crate::domain::storage::{StorageError, StorageRepository, StorageResult, StoredPaths};

pub struct S3StorageRepository {
    client: Client,
    bucket: String,
    public_url: Option<String>,    // untuk presign base (opsional)
    max_upload_bytes: u64,
    presign_ttl: Duration,
}

impl S3StorageRepository {
    pub async fn new(
        endpoint: &str, region: &str, access_key: &str, secret_key: &str,
        bucket: &str, public_url: Option<&str>,
        max_upload_size_mb: u64, presign_ttl_secs: u64,
    ) -> Result<Self, Box<dyn std::error::Error + Send + Sync>> {
        let cfg = aws_config::defaults(aws_config::BehaviorVersion::latest())
            .endpoint_url(endpoint)
            .region(aws_sdk_s3::config::Region::new(region.to_owned()))
            .credentials_provider(aws_sdk_s3::config::Credentials::new(
                access_key, secret_key, None, None, "static",
            ))
            .load()
            .await;
        let config = aws_sdk_s3::Config::from(&cfg).force_path_style(true);
        let client = Client::from_conf(config);
        Ok(Self {
            client,
            bucket: bucket.to_owned(),
            public_url: public_url.map(String::from),
            max_upload_bytes: max_upload_size_mb * 1024 * 1024,
            presign_ttl: Duration::from_secs(presign_ttl_secs),
        })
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
        self.client.put_object()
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
        let resp = self.client.get_object()
            .bucket(&self.bucket)
            .key(key)
            .send()
            .await
            .map_err(|e| {
                if e.is_response() && e.into_service_error().to_string().contains("NoSuchKey") {
                    StorageError::NotFound
                } else {
                    StorageError::Io(e.to_string())
                }
            })?;
        let bytes = resp.body.collect().await
            .map_err(|e| StorageError::Io(e.to_string()))?
            .into_bytes();
        Ok(bytes.to_vec())
    }
}

#[async_trait]
impl StorageRepository for S3StorageRepository {
    // input_relative_path / output_relative_path / image_dir_relative_path / pdf_dir_relative_path:
    //   IDENTIK dengan LocalStorageRepository (format string sama — S3 key = local relative path).
    //   Pertimbangkan ekstrak ke shared helper / default impl agar tidak duplikasi.

    async fn ensure_layout(&self) -> StorageResult<()> {
        // Buat bucket kalau belum ada (best-effort). RustFS/MinIO auto-create tergantung config.
        let _ = self.client.create_bucket()
            .bucket(&self.bucket)
            .send()
            .await;
        Ok(())
    }

    async fn save_input(&self, user_id, job_id, job_type, extension, data) -> StorageResult<StoredPaths> {
        self.check_size(data)?;
        let key = format!("uploads/{}/{}/input.{}", user_id, job_id, extension);
        self.put_object(&key, data, "application/octet-stream").await?;
        // StoredPaths sekarang berisi relative path (key) bukan PathBuf filesystem.
        // ⚠️ Catatan: StoredPaths saat ini PathBuf — perlu ubah ke String, atau bungkus.
        // Lihat §4.4.
        ...
    }

    async fn read_output(&self, job_id, job_type) -> StorageResult<Vec<u8>> {
        let key = format!("outputs/{}/output.{}", job_id, job_type.output_extension());
        self.get_object(&key).await
    }

    async fn delete_job_files(&self, user_id, job_id) -> StorageResult<()> {
        // List objects under uploads/{user_id}/{job_id}/ dan outputs/{job_id}/, delete each.
        // S3 tidak punya "delete directory" — list + batch delete.
        for prefix in &[
            format!("uploads/{}/{}/", user_id, job_id),
            format!("outputs/{}/", job_id),
        ] {
            let mut cont: Option<String> = None;
            loop {
                let list = self.client.list_objects_v2()
                    .bucket(&self.bucket).prefix(prefix)
                    .set_continuation_token(cont.take())
                    .send().await
                    .map_err(|e| StorageError::Io(e.to_string()))?;
                let ids: Vec<_> = list.contents.unwrap_or_default().into_iter()
                    .filter_map(|o| o.key).collect::<Vec<_>>();
                if ids.is_empty() { break; }
                let del = aws_sdk_s3::types::Delete::builder()
                    .set_objects(ids.into_iter()
                        .map(|k| aws_sdk_s3::types::ObjectIdentifier::builder().key(k).build())
                        .collect::<Result<_,_>>()
                        .map_err(|e| StorageError::Io(e.to_string()))?)
                    .build()
                    .map_err(|e| StorageError::Io(e.to_string()))?;
                self.client.delete_objects()
                    .bucket(&self.bucket).delete(del).send().await
                    .map_err(|e| StorageError::Io(e.to_string()))?;
                if list.is_truncated.unwrap_or(false) {
                    cont = list.next_continuation_token;
                } else { break; }
            }
        }
        Ok(())
    }

    async fn presigned_download_url(&self, key: &str, ttl_secs: u64) -> StorageResult<Option<String>> {
        let presign = PresigningConfig::expires_in(Duration::from_secs(ttl_secs))
            .map_err(|e| StorageError::Io(e.to_string()))?;
        let url = self.client.get_object()
            .bucket(&self.bucket).key(key)
            .presigned(presign)
            .await
            .map_err(|e| StorageError::Io(e.to_string()))?
            .uri();
        // Kalau public_url diset, replace base (untuk reverse-proxy/CDN).
        let final_url = if let Some(base) = &self.public_url {
            url.replace(self.endpoint_base(), base)  // helper strip
        } else { url };
        Ok(Some(final_url))
    }

    // ... method lain (save_image_input, save_pdf_input, save_output, read_input,
    //     read_pdf_inputs, save_page_images, read_page_image) — pola sama: put_object/get_object.
}
```

### 4.4 ⚠️ Type mismatch: `StoredPaths` & `PathBuf`

**Masalah**: trait `StorageRepository` saat ini pakai `PathBuf` di `StoredPaths` dan
`save_output` return. Local impl valid (filesystem path), tapi S3 impl tidak punya
filesystem path — hanya object key (string).

**Opsi mitigasi**:
- **A. Ubah `StoredPaths` field jadi `String`** (relative path / S3 key). Local impl pakai
  relative path string, gabung dengan `base_path` saat butuh absolute. **Breaking** — semua
  consumer yang jadi absolute path (`storage_base_path.join(...)`) perlu disesuaikan.
- **B. S3 impl isi `PathBuf` dengan key string** (pakai `PathBuf::from(key)`). Berfungsi
  tapi semantically misleading (path yang bukan path filesystem).
- **C. Pisahkan: `save_output` return key string, `StoredPaths` tetap PathBuf tapi local-only.**

**Rekomendasi: Opsi A** (paling clean jangka panjang). Ini breaking change tapi lokal —
`ConversionJob.input_file`/`output_file` sudah `String` (relative path), jadi sebagian
besar consumer sudah pakai string. Hanya `save_output` return type + `StoredPaths` yang
perlu disesuaikan.

> **Untuk executor**: putuskan Opsi A/B/C di awal. Opsi A paling clean tapi terluas.
> Kalau mau minimize change untuk MVP, Opsi B (PathBuf dari string key) berfungsi tapi
> tambahkan comment bahwa isinya adalah S3 key, bukan FS path.

### 4.5 Config

`src/config/env.rs` — tambah:
```rust
#[validate(length(min = 1, message = "STORAGE_BACKEND is required (local|s3)"))]
pub storage_backend: String,        // default "local"

// S3 config (opsional kalau backend != s3, tapi validate di from_env kalau backend=s3)
pub s3_endpoint: String,
pub s3_region: String,
pub s3_access_key_id: String,
pub s3_secret_access_key: String,
pub s3_bucket: String,
pub s3_public_url: Option<String>,
#[validate(range(min = 60, max = 86400))]
pub s3_presign_ttl_secs: u64,       // default 300
```

Default:
```rust
storage_backend: "local".into(),
s3_endpoint: String::new(),
s3_region: "us-east-1".into(),
// ... kosong, diisi dari env kalau backend=s3
s3_presign_ttl_secs: 300,
```

`.env.example`:
```
# Storage backend: "local" (dev) atau "s3" (prod, RustFS/MinIO/AWS)
STORAGE_BACKEND=local
STORAGE_BASE_PATH=storage           # dipakai kalai backend=local

# S3 / RustFS config (required jika STORAGE_BACKEND=s3)
S3_ENDPOINT=http://localhost:9000
S3_REGION=us-east-1
S3_ACCESS_KEY_ID=rustfsadmin
S3_SECRET_ACCESS_KEY=rustfssecret
S3_BUCKET=task-tools-uploads
S3_PUBLIC_URL=                      # opsional, untuk presigned URL public base (CDN/proxy)
S3_PRESIGN_TTL_SECS=300             # presigned URL kedaluwarsa 5 menit
```

### 4.6 Wiring di `lib.rs`

```rust
let storage: Arc<dyn StorageRepository> = match config.storage_backend.as_str() {
    "s3" => {
        log::info!("Using S3 storage: endpoint={}, bucket={}", config.s3_endpoint, config.s3_bucket);
        Arc::new(S3StorageRepository::new(
            &config.s3_endpoint, &config.s3_region,
            &config.s3_access_key_id, &config.s3_secret_access_key,
            &config.s3_bucket, config.s3_public_url.as_deref(),
            config.max_upload_size_mb, config.s3_presign_ttl_secs,
        ).await?)
    }
    _ => {
        log::info!("Using local storage: base={}", config.storage_base_path);
        Arc::new(LocalStorageRepository::new(&config.storage_base_path, config.max_upload_size_mb))
    }
};
```

### 4.7 Hybrid download handler

`src/presentation/handlers/conversion.rs` — `download_job`:

```rust
pub async fn download_job(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(id): Path<Uuid>,
) -> Result<impl IntoResponse, AppError> {
    let job = state.conversion_service.get_conversion_job_status(id, auth.user_id).await
        .map_err(|_| AppError::NotFound)?;
    if job.status != JobStatus::Done { return Err(AppError::JobNotDone); }

    let key = state.storage.output_relative_path(job.id, job.job_type);

    // Hybrid: coba presigned URL dulu (S3), fallback proxy stream (local / S3 error).
    match state.storage.presigned_download_url(&key, state.config.s3_presign_ttl_secs).await {
        Ok(Some(url)) => {
            // 302 redirect ke presigned URL — client download langsung dari S3.
            Ok(Redirect::to(&url).into_response())
        }
        _ => {
            // Fallback: proxy stream bytes dari storage.
            let bytes = state.storage.read_output(job.id, job.job_type).await
                .map_err(|_| AppError::NotFound)?;
            let filename = format!("converted-{}.{}", job.id, job.job_type.output_extension());
            let headers = [
                (header::CONTENT_TYPE, content_type_for(job.job_type)),
                (header::CONTENT_DISPOSITION, format!("attachment; filename=\"{}\"", filename)),
            ];
            Ok((StatusCode::OK, headers, bytes).into_response())
        }
    }
}
```

> **Catatan**: `state.storage` perlu expose ke handler — saat ini `AppState` punya
> `conversion_service` tapi storage tersembunyi di dalamnya. **Tambah `storage: Arc<dyn StorageRepository>`
> ke `AppState`**, atau ekspos method via `ConversionService`. Rekomendasi: tambah ke AppState.

### 4.8 CORS untuk presigned redirect

Saat S3 mode, browser mengikuti 302 redirect ke RustFS. RustFS perlu konfigurasi CORS:
- Allow origin task-tools frontend (atau `*` untuk presigned GET, aman karena URL signed).
- Allow methods GET.
- Allow headers (none khusus untuk GET).

Ini konfigurasi RustFS side, bukan task-tools. Dokumentasikan di `.env.example` / README.

---

## 5. Build sequence (urutan kerja)

Dipecah agar kompilabel di tiap milestone.

### Milestone A — File Cleanup (independent, no S3)
1. **`src/application/file_cleanup.rs`** BARU: `FileCleanupTask`.
2. **`src/config/env.rs`**: tambah `draft_ttl_hours`, `cleanup_interval_secs`.
3. **`src/lib.rs`**: spawn `FileCleanupTask` di startup.
4. **`.env.example`**: dokumentasikan `DRAFT_TTL_HOURS`, `CLEANUP_INTERVAL_SECS`.
5. Unit test cleanup (mock / DB-skip pattern).
6. `cargo build` + `cargo test`.

> Milestone A bisa dikerjakan & di-merge TERLEBIH DAHULU, terpisah dari S3. Tidak ada
> dependency pada S3. Cleanup pakai `StorageRepository::delete_job_files` yang sudah ada
> (local impl berfungsi).

### Milestone B — S3 impl foundation
7. **`Cargo.toml`**: tambah `aws-sdk-s3`, `aws-config`.
8. **Trait extension**: tambah `presigned_download_url` ke `StorageRepository`
   (local impl return `Ok(None)`).
9. **`src/infrastructure/s3_storage_repository.rs`** BARU: `S3StorageRepository` impl.
10. **`src/config/env.rs`**: tambah `storage_backend` + `s3_*` fields.
11. **`src/infrastructure/mod.rs`**: daftarkan modul.
12. `cargo build` + `cargo test` (S3 impl belum di-wire, local masih default).

### Milestone C — Type adjustment (StoredPaths)
13. Putuskan & terapkan mitigasi `StoredPaths`/`PathBuf` (§4.4). Rekomendasi: Opsi A.
14. Sesuaikan consumer (`save_output` return, `StoredPaths` field).
15. `cargo build` + `cargo test`.

### Milestone D — Wiring & hybrid download
16. **`src/lib.rs`**: wire storage backend berdasarkan `config.storage_backend`.
17. **`src/presentation/state.rs`**: tambah `storage: Arc<dyn StorageRepository>` ke AppState.
18. **`handlers/conversion.rs`**: hybrid `download_job` + `download_job_page`.
19. **`src/application/conversion.rs`**: adjust `download_converted_file`/`download_page`.
20. Integration test: local mode tetap berfungsi, S3 mode (dengan MinIO dev) presign+redirect.
21. `cargo test` + manual test (MinIO lokal via docker-compose).

### Milestone E — Cleanup verification
22. Manual test cleanup dengan file lama (set TTL pendek di dev, verifikasi hapus).
23. Verifikasi cleanup berfungsi di S3 mode (`delete_job_files` list+batch delete).

---

## 6. docker-compose untuk dev S3 (opsional, helpful)

Tambah service MinIO ke `docker-compose.yml` (dev only) untuk test S3 mode lokal:

```yaml
services:
  minio:
    image: minio/minio:latest
    command: server /data --console-address ":9001"
    ports:
      - "9000:9000"
      - "9001:9001"
    environment:
      MINIO_ROOT_USER: minioadmin
      MINIO_ROOT_PASSWORD: minioadmin
    volumes:
      - minio-data:/data
    healthcheck:
      test: ["CMD", "curl", "-f", "http://localhost:9000/minio/health/live"]
      interval: 30s
      timeout: 10s
      retries: 3

volumes:
  minio-data:
```

Dev `.env`:
```
STORAGE_BACKEND=s3
S3_ENDPOINT=http://localhost:9000
S3_ACCESS_KEY_ID=minioadmin
S3_SECRET_ACCESS_KEY=minioadmin
S3_BUCKET=task-tools-dev
```

Bucket auto-create oleh `ensure_layout()`.

---

## 7. Risiko & mitigasi

| Risiko | Mitigasi |
|---|---|
| `aws-sdk-s3` menambah binary size / build time signifikan | Acceptable untuk fitur; alternatif `rust-s3` lebih ringan |
| Presigned URL TTL pendek → client lambat download → URL expired | TTL 5 menit cukup; client bisa retry minta URL baru |
| RustFS private network → 302 redirect ke unreachable host | `S3_PUBLIC_URL` untuk public base, atau fallback proxy |
| CORS RustFS block browser GET | Konfigurasi CORS RustFS (Allow-Origin, GET) |
| `delete_job_files` S3 list+batch delete lambat untuk banyak object | Acceptable untuk ukuran job normal; pagination sudah di-handle |
| Cleanup race dengan active download | TTL 24 jam buffer besar; download selesai dalam detik |
| `StoredPaths` type mismatch (PathBuf vs S3 key string) | Mitigasi §4.4 — putuskan di awal Milestone C |
| Cleanup hapus file yang sebenarnya masih dibutuhkan | Query `updated_at` + status terminal; bukan `created_at` |
| S3 error (RustFS down) saat generate presign | Fallback proxy stream; log warning |

---

## 8. Open questions untuk executor

1. **`StoredPaths` mitigasi**: Opsi A (ubah ke String), B (PathBuf dari key), atau C (pisah)?
   Rekomendasi: A (clean), tapi B minim change untuk MVP.
2. **`presigned_download_url` di trait atau di impl saja**? Rekomendasi: di trait (Opsi A §4.2).
3. **Share RustFS instance dengan TaskDesk atau instance baru**? Rekomendasi: share, beda bucket.
4. **Bucket lifecycle policy RustFS** sebagai backup cleanup? Rekomendasi: ya (defense-in-depth).
5. **`AppState` tambah field `storage` atau expose via service**? Rekomendasi: tambah ke AppState.
6. **Admin endpoint manual cleanup**? Rekomendasi: skip MVP, tambah follow-up kalau butuh.

---

## 9. Referensi

### ADR
- ADR-0004: File Cleanup via Internal Periodic Task
- ADR-0005: Storage Cloud S3-Compatible (RustFS) dengan Hybrid Download

### Kode sumber relevan (status quo)
- `src/domain/storage.rs` — `StorageRepository` trait (16 method)
- `src/infrastructure/local_storage_repository.rs` — impl local (referensi untuk impl S3)
- `src/config/env.rs:45-46` — `file_ttl_hours` (sudah ada, belum dipakai)
- `src/presentation/handlers/conversion.rs:368,516` — `download_job`, `download_job_page`
- `src/application/conversion.rs` — `download_converted_file`, `download_page`
- `src/presentation/state.rs` — `AppState`
- `src/lib.rs` — startup wiring
- `migrations/20260531070019_create_conversion_jobs.sql` — kolom `updated_at`, `status`

### Dokumentasi eksternal
- aws-sdk-s3 Rust: https://docs.rs/aws-sdk-s3
- Presigning: https://docs.rs/aws-sdk-s3/latest/aws_sdk_s3/presigning/index.html
- RustFS: S3-compatible object storage
- MinIO (dev): https://min.io/docs/minio/linux/index.html
