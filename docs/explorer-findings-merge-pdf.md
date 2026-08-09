# Explorer Findings: Merge PDF (`POST /api/v1/tools/merge-pdf`)

> Research-only artifact for MVP 3. Maps existing patterns from Compress PDF + Image-to-PDF to a synchronous multi-file merge endpoint.
>
> **Date:** 2026-08-07 · **lopdf:** 0.40.0 (already in `Cargo.toml`)

---

## 1. Goal (from TASKS.md)

- Upload several PDF files
- Determine page/file order (optional reorder of uploaded files)
- Produce one merged PDF
- **Synchronous flow** like Compress PDF: upload → process → save → return `download_url` in one request (job status `Done` immediately)
- Download via existing `GET /api/v1/convert/jobs/{id}/download`

---

## 2. Recommended Architecture

```
Client ──POST /api/v1/tools/merge-pdf (multipart)──► Handler
         │                                              │
         │                              read_uploaded_pdfs (mirror read_uploaded_images)
         │                                              ▼
         │                              ConversionService::merge_pdf (mirror compress_pdf)
         │                                   validate each PDF (PdfValidator)
         │                                   save inputs (multi-file storage)
         │                                   PdfMerger::merge (LopdfPdfMerger)
         │                                   save output + create job(Done) + activity log
         ▼
   200 OK MergePdfResponse { job_id, file_count, total_pages, download_url, ... }
```

| Layer | New / Modified | Responsibility |
|-------|----------------|----------------|
| **Domain** | `pdf_merger.rs` (NEW) | `PdfMerger` trait |
| **Domain** | `conversion_job.rs` | Add `MergePdf` to `JobType` |
| **Domain** | `storage.rs` | Multi-PDF input helpers (mirror images) |
| **Domain** | `activity_log.rs` | `merge_pdf(...)` factory |
| **Infrastructure** | `lopdf_pdf_merger.rs` (NEW) | `LopdfPdfMerger` using lopdf 0.40 merge pattern |
| **Application** | `conversion.rs` | `merge_pdf` use case + `MergePdfResult` |
| **Application** | `error.rs` | Likely no new variant (use `InvalidFile` / `Unexpected`) |
| **Presentation** | handlers, dto, router, openapi | Handler + DTOs + route registration |
| **lib.rs** | DI wiring | `LopdfPdfMerger` in `Converters` |
| **config/env.rs** | Optional | Max file count / total size limits (or hardcode like image-to-pdf) |

**Engine choice:** `lopdf` pure Rust — **no new crates**. There is **no** `Document::merge()` high-level API in lopdf 0.40; use the official `examples/merge.rs` object-renumbering pattern (see §10).

**Sync vs async trait:** Mirror `ImageToPdfConverter` (sync `fn merge`) rather than `PdfCompressor` (async subprocess). Application method stays `async` for storage/DB I/O; call merger via `tokio::task::spawn_blocking` if merge CPU time is a concern.

---

## 3. Exact Signatures to Touch

### 3.1 `src/domain/conversion_job.rs`

**Current `JobType` enum** (add variant):

```rust
pub enum JobType {
    // ... existing ...
    CompressPdf,
    MergePdf,   // ADD
}
```

**`output_extension`** — add arm:

```rust
JobType::WordToPdf | JobType::ImageToPdf | JobType::CompressPdf | JobType::MergePdf => "pdf",
```

**`is_valid_input`** — add `MergePdf` alongside other PDF inputs:

```rust
JobType::PdfToWord | JobType::PdfToImage | JobType::PdfToExcel
    | JobType::PdfToPpt | JobType::CompressPdf | JobType::MergePdf => extension.eq_ignore_ascii_case("pdf"),
```

**`default_input_extension`** — add:

```rust
JobType::PdfToWord | ... | JobType::CompressPdf | JobType::MergePdf => "pdf",
```

No changes needed to `ConversionJobRepository` trait or `ConversionJob` struct fields.

---

### 3.2 `src/domain/pdf_merger.rs` (NEW — mirror `pdf_compressor.rs`)

```rust
type DynError = Box<dyn std::error::Error + Send + Sync>;

pub trait PdfMerger: Send + Sync {
    /// Merge PDFs in order. Each slice is raw PDF bytes.
    /// Returns merged PDF bytes.
    fn merge(&self, inputs: &[&[u8]]) -> Result<Vec<u8>, DynError>;
}
```

Optional helper struct (application layer, not domain):

```rust
pub struct MergePdfResult {
    pub job_id: Uuid,
    pub file_count: usize,
    pub total_pages: usize,
    pub input_size_bytes: u64,
    pub merged_size_bytes: u64,
    pub download_url: String,
}
```

---

### 3.3 `src/domain/pdf_validator.rs` (reuse as-is)

```rust
pub struct PdfInfo {
    pub page_count: usize,
    pub file_size_bytes: u64,
    pub is_encrypted: bool,
}

pub enum PdfValidationError { EmptyFile, FileTooLarge { ... }, InvalidMagicBytes, CorruptOrUnreadable, PasswordProtected }

pub trait PdfValidator: Send + Sync {
    fn validate(&self, bytes: &[u8]) -> Result<PdfInfo, PdfValidationError>;
}
```

Merge flow validates **each** uploaded file individually before merge.

---

### 3.4 `src/domain/storage.rs` (extend for multi-PDF inputs)

**Existing image pattern** (reference):

```rust
fn image_dir_relative_path(&self, user_id: Uuid, job_id: Uuid) -> String;
async fn save_image_input(&self, user_id: Uuid, job_id: Uuid, index: usize, extension: &str, data: &[u8]) -> StorageResult<()>;
```

**Recommended additions** (mirror naming):

```rust
fn pdf_dir_relative_path(&self, user_id: Uuid, job_id: Uuid) -> String;
// => "uploads/{user_id}/{job_id}/pdfs/"

async fn save_pdf_input(
    &self,
    user_id: Uuid,
    job_id: Uuid,
    index: usize,
    data: &[u8],
) -> StorageResult<()>;
// => writes uploads/{user_id}/{job_id}/pdfs/input_{index:03}.pdf
```

**Alternative (minimal diff):** Reuse `save_image_input` with `extension = "pdf"` — works mechanically but stores under `images/` path (semantically confusing; not recommended).

**Output** — reuse existing:

```rust
async fn save_output(&self, job_id: Uuid, job_type: JobType, data: &[u8]) -> StorageResult<PathBuf>;
fn output_relative_path(&self, job_id: Uuid, job_type: JobType) -> String;
// => outputs/{job_id}/output.pdf
```

---

### 3.5 `src/infrastructure/lopdf_pdf_merger.rs` (NEW — mirror `image_to_pdf_converter.rs` + lopdf example)

```rust
pub struct LopdfPdfMerger;

impl LopdfPdfMerger {
    pub fn new() -> Self { Self }
}

impl PdfMerger for LopdfPdfMerger {
    fn merge(&self, inputs: &[&[u8]]) -> Result<Vec<u8>, DynError> { ... }
}
```

Implementation sketch (from lopdf `examples/merge.rs`, simplified — no bookmarks):

1. `Document::load_mem(bytes)` for each input (ordered)
2. For each doc: `doc.renumber_objects_with(max_id)`; update `max_id = doc.max_id + 1`
3. Collect page objects + non-Page/Catalog/Pages objects into target `Document`
4. Rebuild `Pages` dictionary (`Count`, `Kids`) and `Catalog` → set `trailer.Root`
5. `document.renumber_objects()` (optional: `document.compress()`)
6. `document.save_to(&mut buffer)?`

Key lopdf APIs used:

| API | Location | Purpose |
|-----|----------|---------|
| `Document::load_mem(&[u8]) -> Result<Document>` | `reader.rs` | Parse each input |
| `Document::with_version("1.5")` | `creator.rs` | Empty target doc |
| `doc.get_pages() -> BTreeMap<u32, ObjectId>` | `document.rs` | Ordered page IDs |
| `doc.renumber_objects_with(starting_id: u32)` | `processor.rs` | Avoid object ID collisions |
| `doc.max_id` | `Document` field | Track next ID |
| `document.save_to(&mut W) -> Result<()>` | `writer.rs` | Serialize to bytes |
| `document.renumber_objects()` | `processor.rs` | Final cleanup |

---

### 3.6 `src/application/conversion.rs`

**Extend `Converters`:**

```rust
pub struct Converters {
    pub uno: Arc<dyn UnoConverter>,
    pub image_to_pdf: Arc<dyn ImageToPdfConverter>,
    pub pdf_to_image: Arc<dyn PdfToImageConverter>,
    pub pdf_compressor: Arc<dyn PdfCompressor>,
    pub pdf_merger: Arc<dyn PdfMerger>,   // ADD
}
```

**New use case** (template: `compress_pdf` + multi-file from `upload_image_to_pdf`):

```rust
pub async fn merge_pdf(
    &self,
    user_id: Uuid,
    files: &[(Vec<u8>, String)],   // (bytes, original_filename)
    order: Option<&[usize]>,
) -> Result<MergePdfResult, ApplicationError>
```

Flow:

1. Guard: `files.is_empty()` → `InvalidFile("At least one PDF is required")`
2. Guard: max count (recommend **50**, same as `upload_image_to_pdf`)
3. Resolve `ordered_indices` (same logic as `upload_image_to_pdf` lines 182–191)
4. Validate extension + `self.validators.pdf.validate(bytes)` for each file; accumulate `total_pages`, `input_size_bytes`
5. `job_id = Uuid::new_v4()`
6. Save each PDF via `save_pdf_input(user_id, job_id, seq, bytes)` in order
7. `input_path = self.storage.pdf_dir_relative_path(user_id, job_id)`
8. `start = Instant::now()`
9. `merged = self.converters.pdf_merger.merge(ordered_byte_slices)?` (possibly `spawn_blocking`)
10. `save_output(job_id, JobType::MergePdf, &merged)`
11. Create job with `status = Done`, `output_file = output_relative`, `duration_ms`
12. `job_repo.create_job(&job)`
13. `ActivityLog::merge_pdf(...)`
14. Return `MergePdfResult { job_id, file_count, total_pages, input_size_bytes, merged_size_bytes, download_url }`

**`download_converted_file`** — add `JobType::MergePdf` to PDF content-type arm (line ~665).

---

### 3.7 `src/application/error.rs`

Current variants — **no merge-specific external service**:

```rust
pub enum ApplicationError {
    // ...
    InvalidFile(String),
    CompressionUnavailable,  // NOT applicable to merge
    Unexpected(DynError),
}
```

Recommend: map lopdf merge failures → `ApplicationError::Unexpected` or `InvalidFile("Failed to merge PDFs: ...")` for user-facing clarity. Optional future variant: `MergeFailed(String)`.

`PdfValidationError` → `ApplicationError` mapping already exists.

---

### 3.8 `src/presentation/handlers/conversion.rs`

**New handler** (mirror `upload_compress_pdf` status 200 + `upload_image_to_pdf` multipart):

```rust
pub async fn upload_merge_pdf(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError>
```

**New helper** (mirror `read_uploaded_images` — reuse or generalize):

```rust
async fn read_uploaded_pdfs(
    multipart: &mut Multipart,
) -> Result<(Vec<(Vec<u8>, String)>, Option<Vec<usize>>), AppError>
```

Logic identical to `read_uploaded_images` (lines 674–721): repeated `file` fields + optional `order` text field.

**Existing helpers for reference:**

```rust
async fn read_uploaded_file(multipart: &mut Multipart) -> Result<(Vec<u8>, String), AppError>
async fn read_uploaded_images(multipart: &mut Multipart) -> Result<(Vec<(Vec<u8>, String)>, Option<Vec<usize>>), AppError>
async fn read_compress_pdf_upload(multipart: &mut Multipart) -> Result<(Vec<u8>, String, CompressionLevel), AppError>
fn multipart_error(message: String) -> AppError
```

---

### 3.9 `src/presentation/dto/conversion.rs`

```rust
#[derive(Debug, ToSchema)]
pub struct MergePdfRequest {
    #[schema(value_type = Vec<String>, format = Binary)]
    pub files: Vec<String>,           // repeated multipart `file`

    #[schema(value_type = Option<String>, example = "0,2,1")]
    pub order: Option<String>,        // comma-separated 0-based indices (matches image-to-pdf)
}

#[derive(Debug, Serialize, ToSchema)]
pub struct MergePdfResponse {
    pub job_id: uuid::Uuid,
    pub file_count: usize,
    pub total_pages: usize,
    pub input_size_bytes: u64,
    pub merged_size_bytes: u64,
    pub download_url: String,
}
```

---

### 3.10 `src/presentation/router.rs`

Add alongside compress route (line ~91):

```rust
.route("/api/v1/tools/merge-pdf", post(conversion::upload_merge_pdf))
```

---

### 3.11 `src/presentation/openapi.rs`

- Add `conversion::upload_merge_pdf` to `paths(...)`
- Add `MergePdfRequest`, `MergePdfResponse`, `ApiResponse<MergePdfResponse>` to `components(schemas(...))`

---

### 3.12 `src/lib.rs`

Wire merger in `Converters`:

```rust
use self::infrastructure::lopdf_pdf_merger::LopdfPdfMerger;
// ...
Converters {
    // ...
    pdf_merger: Arc::new(LopdfPdfMerger::new()),
}
```

No new env vars required (unlike Ghostscript). Optional future: `MERGE_MAX_FILES`, `MERGE_MAX_TOTAL_MB`.

---

### 3.13 `src/config/env.rs`

No changes strictly required. Limits can be hardcoded in `merge_pdf` (match image-to-pdf `50` max files). Optional:

```rust
pub merge_max_files: u32,        // default 50
pub merge_max_total_size_mb: u64, // default = MAX_UPLOAD_SIZE_MB * merge_max_files or separate cap
```

---

### 3.14 `src/domain/activity_log.rs`

Add factory (mirror `compress_pdf`):

```rust
pub fn merge_pdf(
    user_id: Uuid,
    job_id: Uuid,
    file_count: usize,
    total_pages: usize,
    input_size_bytes: i64,
    merged_size_bytes: i64,
) -> Self
// action: "merge_pdf"
// metadata: { file_count, total_pages, input_size_bytes, merged_size_bytes }
```

---

### 3.15 `src/domain/mod.rs` + `src/infrastructure/mod.rs`

```rust
pub mod pdf_merger;           // domain
pub mod lopdf_pdf_merger;     // infrastructure
```

---

### 3.16 `src/application/conversion_worker.rs`

Add guard (mirror `CompressPdf`):

```rust
JobType::MergePdf => Err("MergePdf jobs are processed synchronously".into()),
```

---

### 3.17 `src/infrastructure/unoserver_client.rs`

Add to `from_job_type`:

```rust
JobType::MergePdf => ConvertFormat::Pdf,
```

(Defensive only — merge won't call UnoConverter.)

---

### 3.18 `src/presentation/response/error.rs`

No new `AppError` mapping needed if using existing `ApplicationError` variants.

---

## 4. Multipart Contract Proposal

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `file` | binary (repeatable) | Yes (≥2 recommended, ≥1 minimum) | PDF files to merge |
| `order` | text | No | Comma-separated **0-based indices** into upload order, e.g. `"2,0,1"` |

**Note:** Existing image-to-pdf uses **comma-separated** indices, not JSON. Recommend matching that convention for API consistency (TASKS mention of "JSON array" should be interpreted as "ordered list of indices" — wire format is CSV string).

Example `curl`:

```bash
curl -X POST /api/v1/tools/merge-pdf \
  -H "Authorization: Bearer $TOKEN" \
  -F "file=@a.pdf" \
  -F "file=@b.pdf" \
  -F "file=@c.pdf" \
  -F "order=2,0,1"
```

Validation rules (mirror `upload_image_to_pdf`):

- At least 1 file (recommend requiring ≥2 in product spec)
- Max 50 files
- Each file: `.pdf` extension + `PdfValidator` (magic bytes, size, not encrypted)
- If `order` present: `order.len() == files.len()`, all indices valid and unique
- Default order: `0..files.len()` (upload sequence)

---

## 5. Sync Flow (mirrors `compress_pdf`)

```
POST /api/v1/tools/merge-pdf
  → validate all PDFs
  → save inputs to storage
  → merge in-process (lopdf)
  → save outputs/{job_id}/output.pdf
  → INSERT conversion_jobs (status=done, output_file set)
  → activity_log (merge_pdf)
  → 200 OK MergePdfResponse
```

**Job record:**

- `job_type`: `merge_pdf`
- `status`: `done` (NOT draft/queued)
- `input_file`: `uploads/{user_id}/{job_id}/pdfs/` (directory, like image-to-pdf)
- `output_file`: `outputs/{job_id}/output.pdf`
- `duration_ms`: merge wall time

**Download:** existing `GET /api/v1/convert/jobs/{id}/download` — no new endpoint.

---

## 6. Response Shape Proposal

```json
{
  "success": true,
  "message": "PDFs merged successfully",
  "data": {
    "job_id": "550e8400-e29b-41d4-a716-446655440000",
    "file_count": 3,
    "total_pages": 42,
    "input_size_bytes": 2500000,
    "merged_size_bytes": 2480000,
    "download_url": "/api/v1/convert/jobs/550e8400-e29b-41d4-a716-446655440000/download"
  }
}
```

HTTP **200 OK** (not 202), matching compress-pdf.

---

## 7. File-by-File Implementation Checklist

| # | File | Action |
|---|------|--------|
| 1 | `docs/spec-merge-pdf.md` | Write spec mirroring `docs/spec-compress-pdf.md` |
| 2 | `src/domain/pdf_merger.rs` | Create trait |
| 3 | `src/domain/conversion_job.rs` | Add `MergePdf` + update 3 methods |
| 4 | `src/domain/storage.rs` | Add `pdf_dir_relative_path`, `save_pdf_input` |
| 5 | `src/infrastructure/local_storage_repository.rs` | Implement new storage methods |
| 6 | `src/infrastructure/lopdf_pdf_merger.rs` | Implement merge via lopdf example pattern |
| 7 | `src/infrastructure/mod.rs` | Export module |
| 8 | `src/domain/mod.rs` | Export module |
| 9 | `src/domain/activity_log.rs` | Add `merge_pdf()` |
| 10 | `src/application/conversion.rs` | `MergePdfResult`, `Converters.pdf_merger`, `merge_pdf()` |
| 11 | `src/application/conversion_worker.rs` | Sync guard for `MergePdf` |
| 12 | `src/infrastructure/unoserver_client.rs` | `MergePdf` in `from_job_type` |
| 13 | `src/presentation/dto/conversion.rs` | `MergePdfRequest`, `MergePdfResponse` |
| 14 | `src/presentation/handlers/conversion.rs` | `upload_merge_pdf`, `read_uploaded_pdfs` |
| 15 | `src/presentation/router.rs` | Route registration |
| 16 | `src/presentation/openapi.rs` | Path + schema registration |
| 17 | `src/lib.rs` | DI wiring |
| 18 | `tests/support/fixtures.rs` | `multipart_merge_pdf_body()` helper |
| 19 | `tests/support/mocks.rs` | `MockPdfMerger` + wire in `conversion_service()` |
| 20 | `tests/support/app.rs` | Wire real `LopdfPdfMerger` |
| 21 | `tests/conversion_use_cases.rs` | Unit test `merge_pdf` with mocks |
| 22 | `tests/api_integration.rs` | Integration tests for endpoint |
| 23 | `tests/openapi_test.rs` | Add `/api/v1/tools/merge-pdf` to expected paths |
| 24 | `TASKS.md` | Mark Merge PDF done when complete |

**No DB migration** — `job_type` is `TEXT` in PostgreSQL, new enum variant is application-level only.

---

## 8. Test Plan

### Unit tests

| Test | Location | Notes |
|------|----------|-------|
| `LopdfPdfMerger` merges 2 minimal PDFs | `src/infrastructure/lopdf_pdf_merger.rs` or `tests/` | Use `fixtures::create_pdf_with_pages(1)` × 2; assert output has 2 pages |
| Order respected | same | 3 PDFs with distinct page text; verify page order |
| Empty input rejected | merger unit test | `merge(&[])` → error |
| Encrypted PDF rejected | validator test (existing) | Already covered by `LopPdfValidator` |
| `merge_pdf` use case | `tests/conversion_use_cases.rs` | Mock merger + storage; assert `JobStatus::Done`, activity log `merge_pdf` |
| Order length mismatch | use case test | `InvalidFile` |
| Max files exceeded | use case test | `InvalidFile` |

### Integration tests (`tests/api_integration.rs`)

| Test | Expected |
|------|----------|
| `POST /api/v1/tools/merge-pdf` without token | 401 |
| Upload 2 valid PDFs | 200, `data.file_count == 2`, `download_url` present |
| Download merged file | 200, `Content-Type: application/pdf`, valid `%PDF` header |
| Upload non-PDF | 400 `INVALID_FILE` |
| Single file only | 200 or 400 (product decision: allow 1 = noop merge vs require ≥2) |
| Invalid order | 400 `INVALID_ORDER` |
| OpenAPI path registered | `tests/openapi_test.rs` |

### Fixtures to add (`tests/support/fixtures.rs`)

```rust
pub fn multipart_merge_pdf_body(
    filenames: &[&str],
    pdf_bytes_list: &[&[u8]],
    order: Option<&str>,
) -> (String, Vec<u8>)
```

Mirror manual multipart construction in `multipart_pdf_body`.

### Mock (`tests/support/mocks.rs`)

```rust
pub struct MockPdfMerger;
impl PdfMerger for MockPdfMerger {
    fn merge(&self, inputs: &[&[u8]]) -> Result<Vec<u8>, DynError> {
        // Return minimal_valid_pdf() or concat marker bytes
    }
}
```

---

## 9. lopdf 0.40 Merge Capabilities

**Confirmed in `Cargo.toml`:** `lopdf = "0.40.0"`

**No built-in `Document::merge()`** — merging is manual. Official reference: `lopdf-0.40.0/examples/merge.rs`.

**Core algorithm (simplified, no bookmarks/TOC):**

```rust
let mut max_id = 1u32;
let mut merged = Document::with_version("1.5");
let mut all_pages: BTreeMap<ObjectId, Object> = BTreeMap::new();
let mut all_objects: BTreeMap<ObjectId, Object> = BTreeMap::new();

for bytes in inputs {
    let mut doc = Document::load_mem(bytes)?;
    doc.renumber_objects_with(max_id);
    max_id = doc.max_id + 1;

    for (page_id, page_obj) in doc.get_pages().into_values().map(|id| {
        (id, doc.get_object(id).unwrap().clone())
    }) {
        all_pages.insert(page_id, page_obj);
    }
    for (id, obj) in doc.objects {
        match obj.type_name().unwrap_or(b"") {
            b"Page" | b"Catalog" | b"Pages" | b"Outlines" | b"Outline" => {}
            _ => { all_objects.insert(id, obj); }
        }
    }
}
// ... rebuild Pages + Catalog (see full example) ...
merged.save_to(&mut buf)?;
```

**Useful methods:**

- `Document::load_mem`, `save_to`
- `get_pages()`, `page_iter()`
- `renumber_objects_with`, `renumber_objects`
- `get_object`, `objects` map manipulation
- Optional: `document.compress()` for smaller output (CPU cost)

**Limitations (from example comments):**

- Bookmarks/outlines stripped in basic merge (`Outlines` removed)
- Complex PDFs (forms, layers, embedded files) may need extra handling
- Encrypted PDFs must be rejected upfront (validator already checks `is_encrypted()`)

---

## 10. Risks & Open Questions

| # | Risk / Question | Recommendation |
|---|-----------------|----------------|
| 1 | **Minimum file count** — merge 1 file? | Allow 1 (identity) or require ≥2; document in spec |
| 2 | **Total upload size** — 50 × 50MB could OOM | Add `merge_max_total_size_mb` or validate sum of sizes ≤ cap |
| 3 | **CPU blocking** — large merges block Tokio worker | Use `spawn_blocking` for lopdf merge |
| 4 | **Complex PDF features** — forms, portfolios, annotations | MVP: best-effort page append; document known limitations |
| 5 | **Duplicate filenames** | Irrelevant — order is by index, not filename |
| 6 | **Storage layout** | New `pdfs/` subdir vs reusing `images/` — prefer dedicated `pdfs/` |
| 7 | **Order wire format** | Use CSV string (match image-to-pdf), not JSON body |
| 8 | **Page count in response** | Sum of per-file `PdfInfo.page_count` after validation |
| 9 | **No external dependency failure** | Unlike compress, no 503 path — failures are 400/500 |
| 10 | **Bookmark preservation** | Defer to post-MVP; lopdf example strips outlines |

---

## 11. Pattern Cross-Reference Summary

| Concern | Copy from |
|---------|-----------|
| Sync one-shot endpoint | `compress_pdf` / `upload_compress_pdf` |
| Multi-file + order multipart | `upload_image_to_pdf` / `read_uploaded_images` |
| Domain trait + infra impl | `PdfCompressor` / `GhostscriptPdfCompressor` |
| Pure Rust PDF ops | `LopImageToPdfConverter` (lopdf Document API) |
| PDF validation | `LopPdfValidator` / `PdfValidator` |
| Job Done immediately | `compress_pdf` lines 488–494 |
| Activity logging | `ActivityLog::compress_pdf` |
| OpenAPI registration | `CompressPdfRequest/Response` pattern |
| Test mocks | `MockPdfCompressor` → `MockPdfMerger` |
| Worker exclusion | `CompressPdf` sync guard in `conversion_worker.rs` |

---

## 12. Spec Template

Create `docs/spec-merge-pdf.md` following `docs/spec-compress-pdf.md` sections:

1. Objective / user story / success criteria
2. Tech stack (lopdf 0.40, no new deps)
3. Multipart contract table
4. Project structure (file tree)
5. Code style snippets (trait, use case, handler)
6. Testing strategy
7. Boundaries (validate magic bytes, reject encrypted, max files)
8. Success criteria checklist

---

## Post-async regression fixes (2026-08-08)

### CRITICAL — double order application
Draft path (`create_merge_pdf_draft`) already persists inputs in final order
(`input_000` = first output page). Worker `run_merge` was re-applying
`metadata.order`, scrambling results. **Fix:** worker merges disk order as-is;
order metadata is audit-only.

### CRITICAL — order index OOB panic
`order` only checked `len == files.len()`, so `[5,5]` with 2 files panicked on
`files[5]` in the request handler (not isolated by worker spawn). **Fix:**
validate each index is `< files.len()` and unique before any indexing.

### MAJOR — compress output magic bytes
Ghostscript stdout was trusted on exit 0. **Fix:** reject output that does not
start with `%PDF` (`CompressError::InvalidOutput`).

### MAJOR — merge memory cap
Soft guard: combined input size > 100 MiB rejected at draft time.
