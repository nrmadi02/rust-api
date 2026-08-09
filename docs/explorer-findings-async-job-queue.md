# Explorer Findings: Async Job Queue + SSE (MVP 4)

> **Research-only** verification of `docs/spec-async-job-queue.md` + ADR-0003 against current codebase.  
> **Date:** 2026-08-08 · **Verdict:** Spec claims are **accurate**; minor line drift noted below.

---

## Spec / ADR accuracy summary

| Claim | Verified |
|-------|----------|
| Worker is in-process `tokio::spawn` via `ConversionWorker` | ✅ `conversion_worker.rs:43-67` |
| `enqueue_conversion_job` calls `worker.spawn` | ✅ `conversion.rs:946-955` |
| 4 sync job types return error in worker | ✅ `conversion_worker.rs:102-107` |
| 4 sync handlers return 200 + inline result | ✅ handlers `564-726` |
| 4 sync service methods process inline, create job as `Done` | ✅ `conversion.rs:459-848` |
| No `claim_next_queued`, no `metadata` column | ✅ |
| No `JobQueueWorker`, `JobEventBroadcaster`, SSE route | ✅ absent |
| `futures-util` / `tokio-stream` / `async-stream` not direct deps | ✅ `Cargo.toml` |
| `tokio` has `features = ["full"]` | ✅ `Cargo.toml:8` |
| `lib.rs::run()` does not spawn background worker | ✅ `lib.rs:43-124` |

**Line drift (spec → actual):** handlers cited as `564-720` → split handler ends at **726**. `enqueue_conversion_job` range `916-958` is correct. ADR cites `async-stream = "0.1"`; spec §3.4 cites `"0.3"` — pick one at implementation time.

---

## 1. `ConversionWorker` (`src/application/conversion_worker.rs`)

### Struct fields (L14-22)

```rust
pub struct ConversionWorker {
    job_repo: Arc<dyn ConversionJobRepository>,
    storage: Arc<dyn StorageRepository>,
    uno_converter: Arc<dyn UnoConverter>,
    image_to_pdf_converter: Arc<dyn ImageToPdfConverter>,
    pdf_to_image_converter: Arc<dyn PdfToImageConverter>,
    storage_base_path: PathBuf,
}
```

`Clone` derive at L14. Constructor `new(...)` L25-41 — same 6 fields.

### `spawn()` (L43-67)

- Clones `self` twice: `worker` + `panic_handler`.
- `tokio::spawn` #1 runs `worker.run(job, start).await`.
- `tokio::spawn` #2 awaits join handle; on error calls `panic_handler.mark_failed(job_id, ...)`.

### `run()` dispatch (L69-136)

1. `update_status(..., Processing, ...)` L70-77 — **note:** status set here, not in `claim_next_queued` (future worker must pick one place).
2. Match on `job.job_type` L82-108:
   - Uno types L83-93: `uno_converter.convert(&input_path, &output_path, &job.job_type).await`
   - `ImageToPdf` L94-97: `convert_images(&image_dir, &output_path)`
   - `PdfToImage` L98-101: `convert_pdf_to_images(&input_path, job.id, &output_path)`
   - Sync types L102-107: hard error strings
3. Success L110-127: `update_status(..., Done, Some(&output_relative), ...)`
4. Failure L128-134: `mark_failed(...)`

### Methods to move to `JobQueueWorker`

| Method | Lines | Signature |
|--------|-------|-----------|
| `convert_images` | 138-159 | `fn(&self, image_dir: &Path, output: &Path) -> Result<(), Box<dyn Error + Send + Sync>>` |
| `convert_pdf_to_images` | 161-203 | `fn(&self, input: &Path, job_id: Uuid, output_zip: &Path) -> Result<(), Box<dyn Error + Send + Sync>>` |
| `create_zip` | 205-221 | `fn(pages: &[(u32, Vec<u8>)]) -> Result<Vec<u8>, Box<dyn Error + Send + Sync>>` (**static**, no `&self`) |
| `mark_failed` | 223-239 | `async fn(&self, job_id: Uuid, error_message: &str, duration_ms: Option<i32>)` |

`convert_pdf_to_images` uses `block_in_place` + `storage.save_page_images` + `create_zip` + writes zip to disk.

Module registered in `src/application/mod.rs:4` as `pub mod conversion_worker;`.

---

## 2. `enqueue_conversion_job` (`src/application/conversion.rs:916-958`)

**Exact flow:**

| Lines | Action |
|-------|--------|
| 921-925 | `find_by_id` → `JobNotFound` |
| 927-929 | ownership check → `JobNotFound` |
| 931-933 | `can_enqueue()` → `JobNotDraft` |
| 934 | `job.enqueue()` (in-memory, sets Queued) |
| 936-939 | `job_repo.update_status(..., Queued, ...)` → `queued_job` |
| 941-944 | activity log `confirm_job` (errors logged, not propagated) |
| **946-955** | **`ConversionWorker::new(...)` + `worker.spawn(queued_job.clone())`** |
| 957 | `Ok(queued_job)` |

**Executor change:** delete L946-955 (worker import L28 can go). Return after Queued update only. Worker loop claims via `claim_next_queued`.

**Gap:** No unit test calls `enqueue_conversion_job` in `tests/conversion_use_cases.rs` (grep: 0 matches).

---

## 3. Four sync service methods — signatures & split points

All four **skip Draft/Queued** today: they set `job.status = JobStatus::Done` before `create_job`.

### `compress_pdf` (L459-553)

```rust
pub async fn compress_pdf(
    &self, user_id: Uuid, file_bytes: &[u8], original_filename: &str, level: CompressionLevel,
) -> Result<CompressPdfResult, ApplicationError>
```

| Phase | Lines | Details |
|-------|-------|---------|
| Validate | 466-477 | extension == pdf; `validators.pdf.validate` |
| Draft setup | 478-491 | `job_id`, `input_path`, `storage.save_input(..., CompressPdf, ...)` |
| **Conversion** | 493-517 | `pdf_compressor.compress(...).await`; `storage.save_output` |
| Stats | 519-526 | sizes, ratio |
| Job + log | 528-544 | `ConversionJob::new_with_id` → **Done** + output + duration; `create_job`; `ActivityLog::compress_pdf` |
| Return | 546-552 | `CompressPdfResult { job_id, original_size_bytes, compressed_size_bytes, compression_ratio, download_url }` |

**Metadata needed:** `{ "level": "medium" }` (store `level.as_str()`).

### `merge_pdf` (L555-660)

```rust
pub async fn merge_pdf(
    &self, user_id: Uuid, files: &[(Vec<u8>, String)], order: Option<&[usize]>,
) -> Result<MergePdfResult, ApplicationError>
```

| Phase | Lines | Details |
|-------|-------|---------|
| Validate | 561-600 | count 1-50; order length; per-file pdf validate |
| Draft setup | 602-610 | `job_id`; loop `save_pdf_input`; `pdf_dir_relative_path` |
| **Conversion** | 612-631 | clone bytes; `spawn_blocking` → `pdf_merger.merge`; `save_output` |
| Job + log | 635-650 | job **Done**; `ActivityLog::merge_pdf` |
| Return | 652-659 | `MergePdfResult { job_id, file_count, total_pages, input_size_bytes, merged_size_bytes, download_url }` |

**Metadata needed:** `{ "order": [2,0,1] }` or omit if natural order.

### `extract_pdf_text` (L662-755)

```rust
pub async fn extract_pdf_text(
    &self, user_id: Uuid, file_bytes: &[u8], original_filename: &str,
) -> Result<ExtractPdfTextResult, ApplicationError>
```

| Phase | Lines | Details |
|-------|-------|---------|
| Validate | 668-679 | extension; pdf validate |
| Draft setup | 680-693 | `save_input(..., ExtractPdfText, ...)` |
| **Conversion** | 695-713 | `spawn_blocking` → `extract`; `save_output` (text bytes) |
| Preview | 715-726 | `TEXT_PREVIEW_MAX_CHARS` = 4096 (L33) |
| Job + log | 728-745 | job **Done**; `ActivityLog::extract_pdf_text` |
| Return | 747-754 | `ExtractPdfTextResult { job_id, page_count, char_count, byte_count, download_url, text_preview }` |

**Metadata:** none required.

### `split_pdf` (L757-848)

```rust
pub async fn split_pdf(
    &self, user_id: Uuid, file_bytes: &[u8], original_filename: &str, ranges_spec: &str,
) -> Result<SplitPdfResult, ApplicationError>
```

| Phase | Lines | Details |
|-------|-------|---------|
| Validate | 764-791 | extension; pdf validate; `parse_page_ranges`; `validate_ranges_against_page_count` |
| Draft setup | 793-799 | `save_input(..., SplitPdf, ...)` |
| **Conversion** | 801-817 | `spawn_blocking` → `split`; **`create_split_zip(&parts)`** (public fn L1060-1091); `save_output` |
| Job + log | 819-837 | job **Done**; `ActivityLog::split_pdf` with normalized ranges |
| Return | 839-847 | `SplitPdfResult { job_id, page_count, part_count, input_size_bytes, zip_size_bytes, download_url, ranges }` |

**Metadata needed:** `{ "ranges": "1-3,5-7,10" }` (original spec string).

**Shared helper:** `create_split_zip` at L1060-1091 is `pub fn` in `conversion.rs` — worker can import it or duplicate ZIP logic from `ConversionWorker::create_zip`.

---

## 4. Four sync handlers (`src/presentation/handlers/conversion.rs`)

| Handler | Lines | Multipart reader | Service call | Response |
|---------|-------|------------------|--------------|----------|
| `upload_compress_pdf` | 564-589 | `read_compress_pdf_upload` L754-804 (`file` + `level`) | `compress_pdf(...)` | **`200 OK`** + `CompressPdfResponse` |
| `upload_merge_pdf` | 608-635 | `read_uploaded_pdfs` (multi `file` + optional `order`) | `merge_pdf(...)` | **`200 OK`** + `MergePdfResponse` |
| `upload_extract_pdf_text` | 654-680 | `read_uploaded_file` L728-752 (`file`) | `extract_pdf_text(...)` | **`200 OK`** + `ExtractPdfTextResponse` |
| `upload_split_pdf` | 699-726 | `read_split_pdf_upload` L806+ (`file` + `ranges`) | `split_pdf(...)` | **`200 OK`** + `SplitPdfResponse` |

**Executor change:** return **`202 ACCEPTED`** + `{ job_id, status: "draft" }` (mirror upload handlers L54, L90, etc.). Multipart readers can stay; call new `create_*_draft` service methods instead.

Routes in `router.rs:94-109`.

---

## 5. Domain (`src/domain/conversion_job.rs`)

### `ConversionJob` (L117-129) — **no `metadata` field**

```rust
pub struct ConversionJob {
    pub id: Uuid,
    pub user_id: Uuid,
    pub job_type: JobType,
    pub status: JobStatus,
    pub input_file: String,
    pub output_file: Option<String>,
    pub error_message: Option<String>,
    pub duration_ms: Option<i32>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}
```

Constructors `new` L132-146, `new_with_id` L148-162 — both default `status: Draft`, no metadata.

### `JobStatus` (L85-115)

Enum order in source: `Draft, Processing, Queued, Done, Failed` (L86-90).

| Method | Lines | Behavior |
|--------|-------|----------|
| `as_str` | 94-102 | snake_case strings |
| `is_terminal` | 104-106 | Done \| Failed |
| `can_enqueue` | 108-110 | Draft only |
| `can_process` | 112-114 | Queued only (**exists, not in spec §2.1**) |

### `ConversionJobRepository` trait (L206-225) — **no `claim_next_queued`**

```rust
async fn create_job(&self, job: &ConversionJob) -> Result<ConversionJob, DynError>;
async fn find_by_id(&self, id: Uuid) -> Result<Option<ConversionJob>, DynError>;
async fn find_by_user(&self, user_id: Uuid, page: u32, per_page: u32, status: Option<JobStatus>)
    -> Result<(Vec<ConversionJob>, u64), DynError>;
async fn update_status(&self, id: Uuid, status: JobStatus, output_file: Option<&str>,
    error_message: Option<&str>, duration_ms: Option<i32>) -> Result<ConversionJob, DynError>;
async fn delete_draft(&self, id: Uuid) -> Result<(), DynError>;
```

Add `claim_next_queued` after L224 (before trait closing brace).

---

## 6. Infrastructure repo (`src/infrastructure/conversion_job_repository.rs`)

All queries use **`sqlx::query_as!`** / **`query!`** / **`query_scalar!`**. No `.sqlx/` cache dir in repo.

### Column lists (must add `metadata` to all SELECT/RETURNING + INSERT)

**`create_job` INSERT** L25-33: `id, user_id, job_type, status, input_file, output_file, error_message` — no `duration_ms` in INSERT (DB default NULL).

**RETURNING / SELECT** (consistent across methods) L35-45, L65-75, L100-110, L159-169:

```
id, user_id, job_type, status, input_file, output_file, error_message, duration_ms, created_at, updated_at
```

With type hints: `job_type as "job_type: JobType"`, `status as "status: JobStatus"`.

**`delete_draft`** L185-194: raw `query!`, `status = 'draft'`.

**`claim_next_queued` impl:** follow spec §3.1; add `metadata` to SELECT once column exists. After migration, run **`cargo sqlx prepare`** (or compile with live DB) — project has **no `SQLX_OFFLINE`** env and **no committed `.sqlx` cache** (see §14).

---

## 7. Migrations — current `conversion_jobs` schema

| Migration | Effect |
|-----------|--------|
| `20260531070019_create_conversion_jobs.sql` | Creates table: `id`, `user_id`, `job_type`, `status` CHECK, `input_path`, `output_path`, `file_size_bytes`, `duration_ms`, `error_message`, timestamps |
| `20260601000000_align_schema_with_rust_structs.sql` | Rename `input_path→input_file`, `output_path→output_file`; DROP `file_size_bytes`, `duration_ms` |
| `20260601000001_set_conversion_jobs_input_file_not_null.sql` | `input_file NOT NULL` |
| `20260601000002_add_conversion_jobs_duration_ms.sql` | Re-add `duration_ms INT` |

**Effective columns:** `id UUID PK`, `user_id UUID FK`, `job_type VARCHAR`, `status VARCHAR` (check: draft/queued/processing/done/failed), `input_file TEXT NOT NULL`, `output_file TEXT`, `error_message TEXT`, `duration_ms INT`, `created_at TIMESTAMPTZ`, `updated_at TIMESTAMPTZ`.

**New migration:** `ALTER TABLE conversion_jobs ADD COLUMN metadata JSONB;` (nullable, per spec §4 Opsi A).

Integration tests run migrations via `sqlx::migrate!("./migrations")` in `tests/support/app.rs:54-57`.

---

## 8. Startup wiring

### `AppState` (`src/presentation/state.rs:8-14`)

```rust
pub struct AppState {
    pub auth_service: Arc<AuthService>,
    pub jwt_service: Arc<JwtService>,
    pub conversion_service: Arc<ConversionService>,
    pub activity_log_service: Arc<ActivityLogService>,
}
```

**Missing (per spec):** `job_event_broadcaster: Arc<JobEventBroadcaster>`.

### `lib.rs::run()` (L43-124)

Order today:
1. `Config::from_env()` L44
2. `PgPool::connect` L45
3. Build `LocalStorageRepository` + `ensure_layout` L47-55
4. Auth stack L57-69
5. `PgActivityLogRepository` L70
6. `ConversionService::new(...)` L73-101 — includes `PgConversionJobRepository`, all validators/converters
7. `ActivityLogService` L102
8. `AppState { ... }` L104-109
9. `build_router().with_state(state)` L111
10. `axum::serve(...)` L117-121

**Inject points for executor:**
- After pool connect, before serve: `reclaim_stale_jobs(&pool, threshold)`
- Before serve: `JobEventBroadcaster::new(16)`, `JobQueueWorker::new(...).run()` via `tokio::spawn`
- Add broadcaster to `AppState`

**Nothing spawned today** — no background tasks.

---

## 9. Router & module registration

### `router.rs` protected group (L39-109)

Single `Router::new()` chain: profile, activity-logs, 8 convert upload routes (202), jobs CRUD/download/confirm, 4 tools routes (200). **No** `/jobs/{id}/events`.

Public (L31-37): health, openapi, auth. Scalar docs L111-113.

### `handlers/mod.rs` (L1-6)

```rust
pub mod activity_log;
pub mod auth;
pub mod conversion;
pub mod health;
pub mod profile;
```

Add `pub mod job_events;` when created.

### `dto/mod.rs` (L1-4)

```rust
pub mod activity_log;
pub mod auth;
pub mod conversion;
```

SSE can reuse DTOs from `job_events` module or add to `dto/conversion.rs`.

---

## 10. `Cargo.toml`

| Item | Value |
|------|-------|
| edition | **`2024`** (L4) |
| tokio | `{ version = "1.40.0", features = ["full"] }` (L8) — includes `sync` for `broadcast` |
| futures-util | **Not a direct dependency** (transitive via axum/sqlx in `Cargo.lock`) |
| tokio-stream | **Not direct** (transitive) |
| async-stream | **Not present** (direct or transitive) |

Spec §3.4 dependency block is correct — all three must be added explicitly for SSE handler.

---

## 11. `Config` (`src/config/env.rs`)

Pattern: `#[derive(Debug, Deserialize, Validate)] pub struct Config` with `#[validate(...)]` fields + `Default` + `from_env()` using `parse_env_var` / `dotenvy::dotenv()`.

**Current fields:** port, database_url, jwt_*, uno_server_*, storage_base_path, max_upload_size_mb, file_ttl_hours, gs_binary_path, gs_timeout_secs.

**Missing WORKER_* vars** from spec §7:
- `worker_poll_interval_ms` (default 1000)
- `worker_stale_job_threshold_secs` (default 120)
- `worker_concurrency` (default 1)

Follow existing `#[validate(range(...))]` + `parse_env_var("WORKER_...")` pattern in `from_env()` and `Default`.

---

## 12. Tests

### `MockConversionJobRepository` (`tests/support/mocks.rs:58-129`)

Implements: `create_job`, `find_by_id`, `find_by_user`, `update_status`, `delete_draft`.

**Missing:** `claim_next_queued`, `metadata` on seeded jobs.

Helper factories: `conversion_service`, `conversion_service_with_pdf_validator`, `conversion_service_with_compressor` (L564-639).

### `tests/support/app.rs`

Mirrors production `AppState` wiring (L125-130) — no broadcaster, no worker spawn. Uses real `PgConversionJobRepository` + live DB.

### Worker test coverage

- **No tests** invoke `ConversionWorker` or `enqueue_conversion_job`.
- Sync tools tested as **200 + Done job** in `tests/conversion_use_cases.rs` (compress L389+, merge L265+) and `tests/api_integration.rs` (compress L893 asserts `StatusCode::OK` L922; merge L436).
- Async upload flow uses **202** in integration tests (e.g. L130).

**Executor must update:** sync tool tests → expect Draft + 202; add mock `claim_next_queued`; optional worker-loop unit test.

---

## 13. Database availability

- `.env` exists with `DATABASE_URL="postgres://postgres:...@localhost/task_tools"` (L2).
- `.env.example` also defines `DATABASE_URL` (L2).
- `tests/support/app.rs:47-48` panics if `DATABASE_URL` unset.
- Migrations applied in test setup — suitable for migration testing when Postgres is running.

---

## 14. Compile / sqlx constraints

| Check | Result |
|-------|--------|
| `SQLX_OFFLINE` in repo | **Not set** (no `.cargo/config`, no CI grep hits) |
| `.sqlx/` directory | **Absent** |
| `sqlx-data.json` | **Absent** |
| `cargo check` | **Passes** (cached build, 2026-08-08) |

**Implication:** `query_as!` macros compile against **live DATABASE_URL** at build time (from `.env`). Adding `metadata` column + new queries requires either:
1. Run migration on local DB, then `cargo build`, optionally `cargo sqlx prepare` to generate cache, or
2. Set `SQLX_OFFLINE=true` after preparing cache (not currently project convention).

---

## Executor surprises checklist

1. **Sync jobs today create `Done` jobs in one request** — MVP 4 must switch to `Draft` + metadata + confirm + worker.
2. **`ConversionWorker::run` sets `Processing` itself** — `claim_next_queued` also sets Processing; remove duplicate when migrating.
3. **`can_process()` already exists** on `JobStatus` — use in worker guard if needed.
4. **`create_split_zip` is public** in `conversion.rs` — reuse from worker for SplitPdf.
5. **CompressPdf merge input pattern differs:** single `save_input` vs merge's multi `save_pdf_input` + directory path — worker must read inputs accordingly.
6. **Activity logs for sync tools fire at upload time today** — decide whether to log on draft create vs job done (spec implies draft create for upload, done stats may move to SSE).
7. **Integration tests hard-code `StatusCode::OK`** for 4 tool endpoints — bulk update required.
8. **No `enqueue_conversion_job` unit test** — add when removing spawn.
9. **ADR vs spec:** `async-stream` version `"0.1"` (ADR L101) vs `"0.3"` (spec L499).

---

## References

- Spec: `docs/spec-async-job-queue.md`
- ADR: `docs/adr/0003-job-queue-and-sse-status-update.md`
- Activity log JSONB precedent: `activity_logs.metadata` (migration `20260601000000` L18)

---

## Verification Issues — Fixed (2026-08-08)

Post-implementation review found 4 issues; all fixed in the same session.

### CRITICAL — SSE hang race (fixed)
**File:** `src/presentation/handlers/job_events.rs`

**Bug:** Handler read DB *before* subscribe. If the worker finished and broadcast
`done` in the gap, the broadcast was a no-op (no channel yet). The stream then
replayed stale `processing` and blocked forever waiting for a terminal event.

**Fix:** Subscribe **first**, then DB read / ownership check, then replay. Any
terminal broadcast after subscribe is buffered by `tokio::broadcast`. On 404 path,
the empty channel is cleaned immediately so the HashMap does not leak.

Unit coverage: `subscribe_first_buffers_terminal_broadcast`.

### MAJOR — Broadcast channel memory leak (fixed)
**File:** `src/application/job_queue_worker.rs`

**Bug:** `JobEventBroadcaster::cleanup` existed and was tested, but production
code never called it after terminal broadcast. Channels accumulated unbounded.

**Fix:** After every terminal broadcast (`done`/`failed`), schedule
`cleanup(job_id)` after `BROADCAST_CLEANUP_GRACE_SECS` (60s) via `tokio::spawn`.

### MINOR — SSE errors returned HTTP 200 (fixed)
**File:** `src/presentation/handlers/job_events.rs`

**Bug:** Handler returned `Sse<...>` infallibly; not-found/not-owner became
`event: error` inside a 200 stream, contradicting OpenAPI 404.

**Fix:** Signature is now `Result<Sse<...>, AppError>`. Ownership/existence
errors map through `AppError::from(ApplicationError)` → HTTP 404 before the
stream is built.

### MINOR — Lagged receiver silent drop (fixed)
**File:** `src/presentation/handlers/job_events.rs`

**Bug:** `BroadcastStream` `Err(Lagged)` was `continue`d, so a lagged terminal
event could hang the client (especially combined with the race above).

**Fix:** On `Lagged`, re-query DB status and emit it; if terminal, close stream.

### Verification after fix
- `cargo build` + `cargo clippy --all-targets -- -D warnings` clean
- `cargo test --lib` (job_events 6 tests incl. new race test)
- `cargo test --test conversion_use_cases` 24 passed
- `cargo test --test api_integration` 30 passed (incl. SSE replay + unauthorized)
