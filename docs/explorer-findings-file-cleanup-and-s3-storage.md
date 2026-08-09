# Explorer Findings: File Cleanup + S3 Storage (MVP4)

> **Date**: 2026-08-08  
> **Scope**: Read-only verification of `docs/spec-file-cleanup-and-s3-storage.md`, ADR-0004, ADR-0005 against current codebase.  
> **Purpose**: Line-accurate fix guide for executor — **no code changes applied**.

---

## Executive Summary

`cargo build` fails with **exactly 7 errors**, all in three files: `s3_storage_repository.rs` (5), `lib.rs` (1), `env.rs` (1). File cleanup, trait extension, handler hybrid download, and `lib.rs` wiring are structurally in place and match the spec/ADRs. The S3 impl chose **Opsi B** (PathBuf holds S3 key strings). Fixing the 7 build errors unblocks compilation; `cargo test --no-run` surfaces **3 additional test-only errors** in `file_cleanup.rs` that the executor should also fix.

---

## A. Source File Inventory (line-accurate)

### A.1 `docs/spec-file-cleanup-and-s3-storage.md`

| Section | Lines | Key content |
|---------|-------|-------------|
| §3 File Cleanup | 99–245 | `FileCleanupTask` design, SQL queries, config, wiring, tests |
| §4 S3 Storage | 248–596 | Trait presign (Opsi A), `S3StorageRepository` sketch, StoredPaths §4.4, config, wiring, hybrid download |
| §4.4 StoredPaths | 461–482 | Opsi A (String, recommended), B (PathBuf from key), C (split) |
| §5 Build sequence | 599–639 | Milestones A–E (cleanup → S3 impl → type adjust → wiring → verify) |
| §7 Risk note | 683–695 | Cleanup uses `updated_at` + terminal status, not `created_at` |

### A.2 `docs/adr/0004-file-cleanup-scheduled-jobs.md`

- **Decision**: Internal periodic task (lines 31–34).
- **SQL policy** (lines 60–69): terminal jobs `status IN ('done','failed')` + `updated_at` cutoff; drafts `status = 'draft'` + `updated_at` cutoff.
- **Wiring**: spawn in `lib.rs` at startup (lines 57–58).

### A.3 `docs/adr/0005-s3-compatible-storage-rustfs.md`

- **Backend**: RustFS/S3-compatible via `S3StorageRepository` (lines 37–46).
- **Download**: Hybrid presigned redirect + proxy fallback (lines 70–90).
- **Key mapping**: identical to local relative paths (lines 62–65).
- **Wiring sketch** (lines 94–98): `match config.storage_backend` in `lib.rs`.

### A.4 `src/domain/storage.rs` — trait (17 methods)

```7:84:src/domain/storage.rs
pub struct StoredPaths {
    pub input: PathBuf,
    pub output: PathBuf,
}
// ...
pub trait StorageRepository: Send + Sync {
    fn input_relative_path(...) -> String;       // L24
    fn output_relative_path(...) -> String;      // L25
    fn image_dir_relative_path(...) -> String;   // L26
    fn pdf_dir_relative_path(...) -> String;     // L27
    async fn ensure_layout(...) -> StorageResult<()>;           // L29
    async fn save_input(...) -> StorageResult<StoredPaths>;      // L31-38
    async fn save_image_input(...) -> StorageResult<()>;         // L40-47
    async fn save_pdf_input(...) -> StorageResult<()>;           // L49-55
    async fn save_output(...) -> StorageResult<PathBuf>;         // L57-62
    async fn read_input(...) -> StorageResult<Vec<u8>>;          // L64-69
    async fn read_output(...) -> StorageResult<Vec<u8>>;        // L70
    async fn read_pdf_inputs(...) -> StorageResult<Vec<Vec<u8>>>; // L73
    async fn delete_job_files(...) -> StorageResult<()>;         // L75
    async fn save_page_images(...) -> StorageResult<()>;         // L77
    async fn read_page_image(...) -> StorageResult<Vec<u8>>;     // L79
    async fn presigned_download_url(&self, key: &str, ttl_secs: u64)
        -> StorageResult<Option<String>>;                        // L81-83
}
```

**Note**: Spec status quo says "16 method" (spec L15, L718) — now **17** after `presigned_download_url` was added per spec §4.2 Opsi A.

### A.5 `src/infrastructure/local_storage_repository.rs` — reference impl

| Concern | Lines | Behavior |
|---------|-------|----------|
| Key builders | 111–125 | Same string scheme as S3 (`uploads/{user}/{job}/input.{ext}`, etc.) |
| `save_input` | 137–151 | Returns `StoredPaths { input: PathBuf, output: PathBuf }` — **real FS paths** |
| `save_output` | 178–187 | Returns absolute FS `PathBuf` via `output_file()` |
| `delete_job_files` | 241–256 | `remove_dir_all` on input + output dirs |
| `presigned_download_url` | 281–283 | `Ok(None)` — local does not presign |

### A.6 `src/infrastructure/s3_storage_repository.rs` — broken impl

| Item | Lines | Notes |
|------|-------|-------|
| **Duplicate import** | 1, 3 | `use std::path::PathBuf;` twice → **E0252** |
| **Struct fields** | 19–26 | `client`, `bucket`, `endpoint`, `public_url`, `max_upload_bytes`, `presign_ttl` |
| **`new()`** | 29–63 | Returns `Result<Self, Box<dyn Error + Send + Sync>>`; uses `force_path_style(true)` |
| **`check_size`** | 69–78 | Same pattern as local |
| **`put_object`** | 80–91 | `put_object().send().await` |
| **`get_object`** | 93–119 | Uses `.as_service_error().map(\|se\| se.code()...)` → **E0599** (trait not in scope) |
| **`apply_public_url`** | 123–131 | Replaces `endpoint` prefix with `public_url` |
| **`ensure_layout`** | 159–184 | `create_bucket`; checks `s.code()` → **E0599** |
| **`save_input`** | 186–204 | **Opsi B**: `PathBuf::from(input_key)` / `PathBuf::from(output_key)` |
| **`save_output`** | 234–257 | **Opsi B**: `Ok(PathBuf::from(key))` |
| **`read_pdf_inputs`** | 274–306 | Paginator loop; `.next().await.map_err(...)` → **E0599** (wrong type) |
| **`delete_job_files`** | 308–361 | List+batch delete with continuation token — **correct pattern** (lines 353–357 use `list.is_truncated.unwrap_or(false)`) |
| **`presigned_download_url`** | 376–397 | Uses `self.presign_ttl` (ignores `_ttl_secs` param); returns `Ok(Some(...))` |
| **Tests** | 400–459 | 3 unit tests: path scheme, `apply_public_url` with/without public URL |

### A.7 `src/domain/conversion_job.rs` — `output_extension`

```27:38:src/domain/conversion_job.rs
pub fn output_extension(&self) -> &str {
    match self {
        JobType::PdfToWord => "docx",
        JobType::WordToPdf | ... | JobType::MergePdf => "pdf",
        JobType::ExtractPdfText => "txt",
        JobType::PdfToImage | JobType::SplitPdf => "zip",
        JobType::PdfToExcel => "xlsx",
        JobType::ExcelToPdf | JobType::PptToPdf => "pdf",
        JobType::PdfToPpt => "pptx",
    }
}
```

Used by S3 `output_filename()` at `s3_storage_repository.rs:65-67`.

### A.8 `src/application/file_cleanup.rs`

| Item | Lines | Status |
|------|-------|--------|
| Struct + `new` | 19–42 | Matches spec §3.1 |
| `run` loop | 45–60 | Interval ticker, error logging |
| **`run_once` SQL** | 66–84 | Uses **`updated_at`** + terminal/draft status — matches spec §7 / ADR-0004 |
| Delete flow | 89–106 | `delete_job_files` then `DELETE FROM conversion_jobs` |
| Unit test | 123–137 | `test_new_durations_correct` — duration math |
| DB tests (ignored) | 307–380 | 5 tests: old terminal delete, recent keep, stale draft delete, recent draft keep, skip queued/processing |
| **Test helper bug** | 257–269 | `Pool::try_use` does not exist → test-compile error |
| **Noop impl bug** | 149–246 | Missing `presigned_download_url` → test-compile error |

**Standalone compile**: Cannot compile until lib crate builds; logic itself matches spec.

### A.9 `src/lib.rs` — S3 wiring

```47:81:src/lib.rs
pub async fn run() -> Result<(), Box<dyn std::error::Error>> {
    // ...
    let storage: Arc<dyn StorageRepository> = match config.storage_backend.as_str() {
        "s3" => {
            // ...
            let s3 = S3StorageRepository::new(
                &config.s3_endpoint,
                &config.s3_region,
                &config.s3_access_key_id,
                &config.s3_secret_access_key,
                &config.s3_bucket,
                config.s3_public_url.as_deref(),
                config.max_upload_size_mb,
                config.s3_presign_ttl_secs,
            )
            .await?;   // ← E0277 line 71
            Arc::new(s3)
        }
        backend => { /* local */ }
    };
```

- **`run()` return type**: `Result<(), Box<dyn std::error::Error>>` (L47) — **not** `Send + Sync`.
- **FileCleanupTask spawn**: lines 179–188 — wired per spec §3.3.
- **`AppState.storage`**: line 196 — `storage_for_state` passed in.

### A.10 `src/config/env.rs`

**Default impl** (lines 82–110) — all new fields present:

| Field | Default |
|-------|---------|
| `storage_backend` | `"local"` |
| `s3_endpoint` | `""` |
| `s3_region` | `"us-east-1"` |
| `s3_access_key_id` | `""` |
| `s3_secret_access_key` | `""` |
| `s3_bucket` | `""` |
| `s3_public_url` | `None` |
| `s3_presign_ttl_secs` | `300` |
| `draft_ttl_hours` | `1` |
| `cleanup_interval_secs` | `3600` |

**E0282 site** (line 134):

```rust
s3_public_url: parse_env_var("S3_PUBLIC_URL").filter(|s| !s.is_empty()),
//                                              ^ closure param `s` type unknown — T of parse_env_var not inferrable
```

### A.11 `src/presentation/handlers/conversion.rs` — hybrid download

| Handler | Lines | Behavior |
|---------|-------|----------|
| `download_job` | 370–403 | Gets job → builds `key` via `state.storage.output_relative_path` → `presigned_download_url(&key, DEFAULT_PRESIGN_TTL_SECS)` → 302 redirect or `read_output` fallback |
| `download_job_page` | 545–584 | Same pattern; key = `format!("outputs/{}/pages/page_{:03}.png", ...)` |
| `DEFAULT_PRESIGN_TTL_SECS` | 755 | Hardcoded `300` (comment says AppState.config not wired yet) |

Uses `Redirect::temporary` (307) not permanent 302 — acceptable for presigned URLs.

### A.12 `src/presentation/state.rs`

```17:17:src/presentation/state.rs
pub storage: Arc<dyn StorageRepository>,
```

No `config` field on `AppState` — handlers cannot read `s3_presign_ttl_secs` from config yet.

### A.13 Dependencies

- `Cargo.toml:39-40`: `aws-config = "1"`, `aws-sdk-s3 = "1"`
- `Cargo.lock`: `aws-sdk-s3 = 1.141.0`

---

## B. Build Errors — Root Cause & Exact Fixes

### Verification: `cargo build 2>&1`

```
error count: 7 (confirmed)
```

Full list:

| # | Code | File:Line | Message |
|---|------|-----------|---------|
| 1 | E0252 | `s3_storage_repository.rs:3:5` | `PathBuf` defined multiple times |
| 2 | E0599 | `s3_storage_repository.rs:104:34` | no method `code` on `&GetObjectError` |
| 3 | E0599 | `s3_storage_repository.rs:104:68` | no method `code` on `&GetObjectError` (same line) |
| 4 | E0277 | `lib.rs:71:19` | `?` can't convert Send+Sync error to non-Send+Sync |
| 5 | E0282 | `env.rs:134:67` | type annotations needed for `&_` |
| 6 | E0599 | `s3_storage_repository.rs:169:31` | no method `code` on `&CreateBucketError` |
| 7 | E0599 | `s3_storage_repository.rs:288:14` | no method `map_err` on `Option<T>` |

Warnings (non-blocking): unused duplicate `PathBuf` import (L3), unused `StreamExt` (L8 — will be used once paginator compiles).

---

### B.1 E0252 — Duplicate `PathBuf` import

**Root cause**: Lines 1 and 3 both import `use std::path::PathBuf;`.

**Fix**: Delete line 3 (keep line 1).

```diff
 use std::path::PathBuf;
-
-use std::path::PathBuf;
-
 use async_trait::async_trait;
```

---

### B.2 E0599 (×2) — `.code()` on `GetObjectError` (line 104)

**Root cause**: In aws-sdk-s3 v1.141.0, `GetObjectError` implements `ProvideErrorMetadata` (re-exported as `aws_sdk_s3::error::ProvideErrorMetadata`). The `.code()` method comes from that trait and is **not in scope**. Compiler help confirms:

```
help: ... import one of them
  1 + use aws_sdk_s3::error::ProvideErrorMetadata;
```

`GetObjectError` variants include `NoSuchKey` (see `aws-sdk-s3-1.141.0/src/operation/get_object.rs:528-533`). There is no `NotFound` variant — checking `"NotFound"` string is unnecessary if using variant match.

**Recommended fix (variant match — no trait import, type-safe)**:

Add import at top of file:
```rust
use aws_sdk_s3::operation::get_object::GetObjectError;
```

Replace lines 101–111:
```rust
            .map_err(|e| {
                let is_not_found = e
                    .as_service_error()
                    .map(|se| matches!(se, GetObjectError::NoSuchKey(_)))
                    .unwrap_or(false);
                if is_not_found {
                    StorageError::NotFound
                } else {
                    StorageError::Io(e.to_string())
                }
            })?;
```

**Alternative (trait import — matches spec sketch style)**:
```rust
use aws_sdk_s3::error::ProvideErrorMetadata;
// ...
.map(|se| se.code() == Some("NoSuchKey"))
```

Both are valid; variant match is preferred for aws-sdk-s3 v1.

---

### B.3 E0277 — `lib.rs:71` error type mismatch

**Root cause**: `S3StorageRepository::new()` returns `Result<_, Box<dyn Error + Send + Sync>>` but `run()` returns `Result<(), Box<dyn Error>>` (without Send+Sync). Rust's `?` requires `From` conversion between error types; `Box<dyn Error>` cannot accept `Box<dyn Error + Send + Sync>` because the trait object sizes differ.

**Recommended fix (a) — map at call site (least invasive)**:

Replace lines 61–71:
```rust
            let s3 = S3StorageRepository::new(
                &config.s3_endpoint,
                &config.s3_region,
                &config.s3_access_key_id,
                &config.s3_secret_access_key,
                &config.s3_bucket,
                config.s3_public_url.as_deref(),
                config.max_upload_size_mb,
                config.s3_presign_ttl_secs,
            )
            .await
            .map_err(|e| format!("S3 init error: {e:?}"))?;
            Arc::new(s3)
```

`String` converts to `Box<dyn Error>` via `Into`.

**Alternative (b)**: Change `new()` return to `Result<Self, Box<dyn Error>>` — wider change, not recommended.

---

### B.4 E0282 — `env.rs:134` type annotation

**Root cause**: `parse_env_var("S3_PUBLIC_URL")` has unconstrained type parameter `T: FromStr`. The `.filter(|s| !s.is_empty())` closure needs to know `T` to type-check `s`.

**Fix** — turbofish on `parse_env_var` (line 134):
```rust
s3_public_url: parse_env_var::<String>("S3_PUBLIC_URL").filter(|s| !s.is_empty()),
```

---

### B.5 E0599 — `.code()` on `CreateBucketError` (line 169)

**Root cause**: Same as B.2 — `ProvideErrorMetadata` not in scope.

**Recommended fix (variant match)**:

Add import:
```rust
use aws_sdk_s3::operation::create_bucket::CreateBucketError;
```

Replace lines 165–173:
```rust
                let already_exists = e
                    .as_service_error()
                    .map(|s| {
                        matches!(
                            s,
                            CreateBucketError::BucketAlreadyOwnedByYou(_)
                                | CreateBucketError::BucketAlreadyExists(_)
                        )
                    })
                    .unwrap_or(false);
```

**Alternative**: `use aws_sdk_s3::error::ProvideErrorMetadata;` then keep `s.code()` comparisons.

---

### B.6 E0599 — `map_err` on `Option` (line 288, paginator loop)

**Root cause**: `paginator.send()` yields a `Stream`. Calling `.next().await` on it (via `futures_util::StreamExt`) returns `Option<Result<ListObjectsV2Output, SdkError<...>>>`, **not** `Result`. The code treats it as `Result` and calls `.map_err()`.

The `delete_job_files` loop (lines 314–357) already handles pagination correctly with direct `list_objects_v2().send().await` + `list.is_truncated.unwrap_or(false)`.

**Fix** — replace lines 284–297:

```rust
        let mut pages = paginator.send();
        while let Some(page_result) = pages.next().await {
            let page = page_result.map_err(|e| StorageError::Io(e.to_string()))?;
            for obj in page.contents.unwrap_or_default() {
                if let Some(key) = obj.key {
                    if key.ends_with(".pdf") {
                        keys.push(key);
                    }
                }
            }
        }
```

Keep `use futures_util::StreamExt;` (line 8) — it provides `.next()` on the paginator stream and the unused-import warning will resolve.

---

## C. StoredPaths / PathBuf Decision (Spec §4.4)

**Choice implemented: Opsi B** — explicitly documented in `s3_storage_repository.rs:17-18, 199-202, 255-256`.

| Method | S3 return | Content |
|--------|-----------|---------|
| `save_input` | `StoredPaths { input, output }` | `PathBuf::from(key_string)` — S3 object keys |
| `save_output` | `PathBuf` | `PathBuf::from(key_string)` |

**Consumer impact**: **None currently.** Grep shows no production code reads `StoredPaths` fields from `save_input` return — callers use `input_relative_path()` separately (e.g. `conversion.rs:131-134`). Worker stores `output_relative` string from `output_relative_path()`, not from `save_output` return value.

**Consistency**: Opsi B applied consistently in both `save_input` and `save_output`. Local impl still returns real FS paths — semantic divergence documented by comments only.

**Spec drift**: Spec §4.4 recommends Opsi A (String migration). Milestone C (spec §5 step 13–14) was skipped in favor of Opsi B for minimal change.

---

## D. File Cleanup Verification

### D.1 SQL uses `updated_at` (not `created_at`)

Confirmed in `file_cleanup.rs:68-70, 78-80`:
```sql
WHERE status IN ('done','failed')
  AND updated_at < NOW() - ($1 || ' hours')::interval
-- ...
WHERE status = 'draft'
  AND updated_at < NOW() - ($1 || ' hours')::interval
```

Matches spec §7 risk table and ADR-0004 lines 79–80.

### D.2 Tests

| Test | Line | Coverage | Runs by default? |
|------|------|----------|-------------------|
| `test_new_durations_correct` | 123 | Duration conversion in `new()` | Yes |
| `test_run_once_deletes_old_terminal_jobs` | 307 | Terminal job > 24h deleted | `#[ignore]` |
| `test_run_once_keeps_recent_terminal_jobs` | 321 | Terminal job < 24h kept | `#[ignore]` |
| `test_run_once_deletes_stale_drafts` | 335 | Draft > 1h deleted | `#[ignore]` |
| `test_run_once_keeps_recent_drafts` | 349 | Draft < 1h kept | `#[ignore]` |
| `test_run_once_skips_non_terminal` | 361 | queued/processing not deleted | `#[ignore]` |

**Total**: 1 always-on unit test + 5 DB integration tests (ignored unless `--ignored`).

### D.3 Test-compile issues (beyond the 7 build errors)

`cargo test --no-run` reports **10 error lines** (7 lib + 3 test-only):

1. **E0046** `file_cleanup.rs:149` — Noop `StorageRepository` stub missing `presigned_download_url`.
   ```rust
   async fn presigned_download_url(&self, _key: &str, _ttl_secs: u64)
       -> crate::domain::storage::StorageResult<Option<String>> {
       Ok(None)
   }
   ```

2. **E0599** `file_cleanup.rs:261` — `sqlx::pool::Pool::try_use` does not exist. Replace `test_pool()` body with direct `LocalStorageRepository`:
   ```rust
   async fn test_pool() -> Option<(PgPool, Arc<dyn StorageRepository>)> {
       let database_url = std::env::var("DATABASE_URL").ok()?;
       let pool = PgPool::connect(&database_url).await.ok()?;
       let storage: Arc<dyn StorageRepository> = Arc::new(
           crate::infrastructure::local_storage_repository::LocalStorageRepository::new(
               std::path::PathBuf::from("/tmp/file_cleanup_test_storage")
                   .join(Uuid::new_v4().to_string()),
               50,
           ),
       );
       Some((pool, storage))
   }
   ```

---

## E. Compile Verification Summary

| Command | Error count | Notes |
|---------|-------------|-------|
| `cargo build 2>&1` | **7** | All documented above; no 8th error |
| `cargo test --no-run 2>&1` | **10 error lines** | Same 7 + E0046 + Pool::try_use + duplicate paginator error in test build |

After fixing the 7 build errors, executor should fix the 2 test-only issues before `cargo test` passes.

---

## F. Surprises / Drift

| Item | Spec/ADR expectation | Actual code | Impact |
|------|---------------------|-------------|--------|
| Trait method count | "16 method" (spec L15) | **17** methods (added `presigned_download_url`) | Doc drift only |
| StoredPaths type | Opsi A recommended (spec §4.4) | **Opsi B** chosen with comments | No consumer break today |
| Spec §4.6 wiring | `.await?` on `S3StorageRepository::new` | Same pattern at `lib.rs:71` | **Does not compile** (E0277) — spec snippet needs fix note |
| Presign TTL | Handler uses `state.config.s3_presign_ttl_secs` (spec §4.7 L564) | Hardcoded `DEFAULT_PRESIGN_TTL_SECS = 300` (conversion.rs:755); S3 impl ignores per-call `ttl_secs`, uses `self.presign_ttl` | Functional but inflexible |
| AppState config | Spec recommends exposing config for TTL | `AppState` has no `config` field (state.rs) | Handler cannot read runtime TTL |
| `get_object` error handling | Spec §4.3 uses `is_response()` + string `contains("NoSuchKey")` | Code uses `as_service_error().code()` (broken until trait imported) | Different API style |
| S3 struct fields | Spec sketch has no `endpoint` field | S3 impl stores `endpoint: String` for `apply_public_url` | Reasonable extension |
| **Worker + S3** | ADR-0005: "all consumer lewat trait" | `job_queue_worker.rs:167-205` still joins `storage_base_path` for converter I/O (`input_path`, `output_path` as local FS) | **S3 mode will not work end-to-end for conversions** even after compile fix — worker must read/write via `StorageRepository` or temp files |
| Milestone C | Spec §5 steps 13–14 type adjustment | Skipped (Opsi B) | Deferred clean migration |
| Milestone D step 19 | Adjust `application/conversion.rs` download methods | Not changed — hybrid logic lives in **handlers** only | Acceptable if service layer unused for download |
| `file_cleanup` Noop test stub | N/A | Missing new trait method | Test compile failure |
| `file_cleanup` `test_pool` | N/A | Uses nonexistent `Pool::try_use` | Test compile failure |

---

## G. Executor Checklist (ordered)

1. Delete duplicate `PathBuf` import (`s3_storage_repository.rs:3`).
2. Fix `GetObjectError` handling (line 104) — variant match or `ProvideErrorMetadata` import.
3. Fix `CreateBucketError` handling (line 169) — variant match or trait import.
4. Fix paginator loop (lines 284–297) — `Option<Result>` pattern.
5. Fix `env.rs:134` — `parse_env_var::<String>(...)`.
6. Fix `lib.rs:71` — `.map_err(|e| format!("S3 init error: {e:?}"))?`.
7. Run `cargo build` — expect 0 errors.
8. Fix `file_cleanup.rs` Noop stub — add `presigned_download_url`.
9. Fix `file_cleanup.rs` `test_pool()` — remove `Pool::try_use`.
10. Run `cargo test` (with `--ignored` + `DATABASE_URL` for DB tests).
11. **Follow-up (not in 7 errors)**: refactor `JobQueueWorker` to stop using `storage_base_path.join()` for S3 mode.

---

## H. aws-sdk-s3 v1 Error API Reference

From `Cargo.lock`: **aws-sdk-s3 1.141.0**.

- Service errors implement `aws_smithy_types::error::metadata::ProvideErrorMetadata`.
- Re-export: `use aws_sdk_s3::error::ProvideErrorMetadata;` then `err.code() -> Option<&str>`.
- Enum variants (preferred):
  - `GetObjectError::NoSuchKey(_)`
  - `CreateBucketError::BucketAlreadyOwnedByYou(_)` | `BucketAlreadyExists(_)`
- Paginator: `StreamExt::next().await` → `Option<Result<Output, SdkError<...>>>`.
