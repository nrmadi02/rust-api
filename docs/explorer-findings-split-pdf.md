# Explorer Findings: Split PDF (`POST /api/v1/tools/split-pdf`)

> Research-only artifact for MVP 3. Maps existing patterns from Compress/Merge/Extract PDF + PdfToImage ZIP output to a synchronous page-range split endpoint.
>
> **Date:** 2026-08-08 · **lopdf:** 0.40.0 · **zip:** 2 (already in `Cargo.toml`)

---

## 1. Goal (from TASKS.md)

- Upload a single PDF
- Split by **page ranges** (user-specified)
- Return a **ZIP** containing the resulting split PDF files
- **Synchronous flow** like Compress/Merge/Extract: upload → validate → process → save → return `download_url` in one request (job status `Done` immediately)
- Download via existing `GET /api/v1/convert/jobs/{id}/download`

---

## 2. Recommended Architecture

```
Client ──POST /api/v1/tools/split-pdf (multipart)──► Handler
         │                                              │
         │                              read_split_pdf_upload (file + ranges)
         │                                              ▼
         │                              ConversionService::split_pdf (mirror compress_pdf)
         │                                   validate PDF (PdfValidator)
         │                                   parse & validate ranges (1-based)
         │                                   save input
         │                                   PdfSplitter::split (LopdfPdfSplitter)
         │                                   pack parts → ZIP (reuse zip crate pattern)
         │                                   save output.zip + create job(Done) + activity log
         ▼
   200 OK SplitPdfResponse { job_id, page_count, part_count, download_url, ... }
```

| Layer | New / Modified | Responsibility |
|-------|----------------|----------------|
| **Domain** | `pdf_splitter.rs` (NEW) | `PdfSplitter` trait + `PageRange` + `SplitPdfPart` |
| **Domain** | `conversion_job.rs` | Add `SplitPdf` to `JobType` (+ `output_extension`, `is_valid_input`, `default_input_extension`) |
| **Domain** | `activity_log.rs` | `split_pdf(...)` factory |
| **Infrastructure** | `lopdf_pdf_splitter.rs` (NEW) | `LopdfPdfSplitter` via lopdf `delete_pages` / `prune_objects` / `renumber_objects` |
| **Application** | `conversion.rs` | `SplitPdfResult`, `Converters.pdf_splitter`, `split_pdf()`, ZIP packing helper |
| **Application** | `error.rs` | No new variant (use `InvalidFile` / `Unexpected`) |
| **Application** | `conversion_worker.rs` | Sync guard for `SplitPdf` |
| **Presentation** | handlers, dto, router, openapi | Handler + DTOs + route registration |
| **lib.rs** | DI wiring | `LopdfPdfSplitter` in `Converters` |
| **tests/support/** | fixtures, mocks, app | Multipart helper, `MockPdfSplitter`, wiring |

**Engine choice:** **lopdf 0.40 pure Rust — no new crates.** The `zip` crate is **already a dependency** (`Cargo.toml` line 35) and is used by `ConversionWorker::create_zip` for `PdfToImage`; reuse the same `ZipWriter` + `SimpleFileOptions` + `CompressionMethod::Deflated` pattern.

**Sync vs async trait:** Mirror `PdfMerger` / `PdfTextExtractor` — sync `fn split`. Application method stays `async` for storage/DB I/O; call splitter via `tokio::task::spawn_blocking`.

**JobType name:** **`SplitPdf`** (serde: `split_pdf`). Consistent with `CompressPdf`, `MergePdf`, `ExtractPdfText`.

**Output extension:** **`zip`** — same as `JobType::PdfToImage` (see `conversion_job.rs` line 34).

---

## 3. Key Design Decisions

### 3.1 How ranges map to output files

**Decision: one output PDF per comma-separated range segment** (not auto one-PDF-per-page).

| Input `ranges` | 10-page PDF | Output ZIP contents |
|----------------|-------------|---------------------|
| `"1-3,5,7-9"` | pages 1–10 | 3 PDFs: pages 1–3, page 5, pages 7–9 |
| `"1,2,3"` | pages 1–10 | 3 PDFs: page 1, page 2, page 3 |
| `"1-10"` | pages 1–10 | 1 PDF: full document (identity split) |

- Each segment produces **one multi-page PDF** when the segment is a range (e.g. `1-3` → 3 pages in one file).
- Single-page segments (`5` or `5-5`) produce a 1-page PDF.
- **Overlapping ranges are allowed** — the same source page may appear in multiple output files (independent copies). Document this in API docs.
- **Gaps are allowed** — pages not covered by any range are simply omitted from all outputs (not an error unless product wants full coverage validation; recommend **no coverage requirement** for MVP).

**Out of scope for MVP:** magic value like `ranges=all` to emit one PDF per page. Users can express per-page split explicitly (`"1,2,3,...,N"`) or we add a post-MVP `mode=per_page` query param.

### 3.2 Ranges wire format

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `file` | binary | Yes | Single PDF file |
| `ranges` | text | Yes | Comma-separated **1-based inclusive** page ranges |

**Format grammar (proposed):**

```
ranges ::= segment ( "," segment )*
segment ::= page | page "-" page
page    ::= positive integer (no leading zeros required)
```

**Examples:**

| Value | Meaning |
|-------|---------|
| `"1-3,5,7-9"` | Part 1: pages 1–3, Part 2: page 5, Part 3: pages 7–9 |
| `"2-2"` | Single page 2 |
| `"10"` | Single page 10 |

**Validation rules:**

- At least one segment after parse
- Each page number ≥ 1
- For `start-end`: `start ≤ end`
- Every page in every range ≤ `PdfInfo.page_count` from validator
- Max segments: **50** (mirror merge max file count)
- Whitespace around commas/dashes trimmed
- Empty or whitespace-only `ranges` → `400 RANGES_REQUIRED`
- Malformed segment → `400 INVALID_RANGES`

**Why 1-based:** Matches lopdf `Document::get_pages()` keys and `Document::extract_text` page numbers (confirmed in extract findings). Differs from merge/image `order` (0-based indices) — document clearly in OpenAPI because this field is page numbers, not file indices.

### 3.3 ZIP entry naming

Mirror `PdfToImage` naming (`page_{:03}.png` in `conversion_worker.rs` lines 216–218):

```
part_{seq:03}_pages_{start}-{end}.pdf   // range with start < end
part_{seq:03}_page_{n}.pdf            // single page (start == end)
```

Examples for `"1-3,5,7-9"`:

```
part_001_pages_1-3.pdf
part_002_page_5.pdf
part_003_pages_7-9.pdf
```

---

## 4. Exact Signatures to Touch

### 4.1 `src/domain/conversion_job.rs`

**Add variant:**

```rust
pub enum JobType {
    // ... existing ...
    ExtractPdfText,
    SplitPdf,   // ADD
}
```

**`output_extension`** — add arm:

```rust
JobType::PdfToImage | JobType::SplitPdf => "zip",
```

**`is_valid_input`** — add alongside other PDF inputs:

```rust
JobType::PdfToWord | JobType::PdfToImage | JobType::PdfToExcel
    | JobType::PdfToPpt | JobType::CompressPdf | JobType::MergePdf
    | JobType::ExtractPdfText | JobType::SplitPdf => extension.eq_ignore_ascii_case("pdf"),
```

**`default_input_extension`** — add:

```rust
JobType::PdfToWord | ... | JobType::ExtractPdfText | JobType::SplitPdf => "pdf",
```

---

### 4.2 `src/domain/pdf_splitter.rs` (NEW — mirror `pdf_merger.rs`)

```rust
type DynError = Box<dyn std::error::Error + Send + Sync>;

/// Inclusive 1-based page range (matches lopdf page numbers).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PageRange {
    pub start: u32,
    pub end: u32,
}

#[derive(Debug, Clone)]
pub struct SplitPdfPart {
    pub range: PageRange,
    pub bytes: Vec<u8>,
}

pub trait PdfSplitter: Send + Sync {
    /// Split `input` into one PDF per requested range. Ranges must already be validated
    /// (in bounds, start <= end). Returns parts in the same order as `ranges`.
    fn split(&self, input: &[u8], ranges: &[PageRange]) -> Result<Vec<SplitPdfPart>, DynError>;
}
```

**Range parser** — recommend domain-level pure function (unit-testable):

```rust
pub fn parse_page_ranges(spec: &str) -> Result<Vec<PageRange>, String>;
pub fn validate_ranges_against_page_count(ranges: &[PageRange], page_count: usize) -> Result<(), String>;
```

Application-layer result:

```rust
pub struct SplitPdfResult {
    pub job_id: Uuid,
    pub page_count: usize,
    pub part_count: usize,
    pub input_size_bytes: u64,
    pub zip_size_bytes: u64,
    pub download_url: String,
    pub ranges: Vec<String>,  // echo normalized segments e.g. ["1-3", "5", "7-9"]
}
```

---

### 4.3 `src/domain/pdf_validator.rs` (reuse as-is)

Single-file flow validates once before split. Provides `page_count` for range bounds checking. Encrypted PDFs rejected via `LopPdfValidator` (`PasswordProtected` → 400).

---

### 4.4 `src/domain/storage.rs` (no new methods)

Reuse single-file paths (same as compress/extract):

| Artifact | Relative path |
|----------|---------------|
| Input PDF | `uploads/{user_id}/{job_id}/input.pdf` |
| Output ZIP | `outputs/{job_id}/output.zip` |

No per-part persistence needed for MVP (ZIP is the deliverable). Unlike `PdfToImage`, which also calls `save_page_images` for individual page PNGs, split can skip intermediate part files on disk.

---

### 4.5 `src/infrastructure/lopdf_pdf_splitter.rs` (NEW)

```rust
pub struct LopdfPdfSplitter;

impl PdfSplitter for LopdfPdfSplitter {
    fn split(&self, input: &[u8], ranges: &[PageRange]) -> Result<Vec<SplitPdfPart>, DynError> {
        let mut parts = Vec::with_capacity(ranges.len());
        for range in ranges {
            parts.push(SplitPdfPart {
                range: *range,
                bytes: self.extract_range(input, *range)?,
            });
        }
        Ok(parts)
    }
}
```

**Recommended per-range algorithm** (lopdf 0.40 `processor.rs`):

1. `Document::load_mem(input)?`
2. Build `keep: HashSet<u32>` from `range.start..=range.end`
3. `delete_list = all_page_numbers.filter(|p| !keep.contains(p))`
4. `doc.delete_pages(&delete_list)` — uses **1-based** page numbers from `get_pages().keys()`
5. `doc.prune_objects()` — remove orphaned objects after page deletion
6. `doc.renumber_objects()`
7. `doc.save_to(&mut buffer)?`

**Alternative (post-MVP optimization):** Extract-only merge pattern — copy selected page objects into a fresh `Document::with_version("1.5")` without full clone+delete. Harder to implement but avoids re-parsing input for each range. MVP: re-parse per range for simplicity (same tradeoff as acceptable for merge/compress scale).

**Key lopdf APIs:**

| API | Location | Purpose |
|-----|----------|---------|
| `Document::load_mem(&[u8])` | `reader.rs` | Parse input (once per range for MVP) |
| `Document::get_pages() -> BTreeMap<u32, ObjectId>` | `document.rs` | 1-based page numbers → object IDs |
| `Document::page_iter()` | `document.rs` | Ordered page object IDs |
| `Document::delete_pages(&[u32])` | `processor.rs` | Remove pages by 1-based number |
| `Document::delete_object(ObjectId)` | `processor.rs` | Used internally by delete_pages |
| `Document::prune_objects() -> Vec<ObjectId>` | `processor.rs` | Drop unreferenced objects |
| `Document::renumber_objects()` | `processor.rs` | Compact object IDs after deletion |
| `Document::save_to(&mut W)` | `writer.rs` | Serialize sub-PDF |

**No official `examples/split.rs`** in lopdf 0.40 — split is compose of `delete_pages` + save. Merge example (`examples/merge.rs`) remains reference if extract-only approach is pursued later.

---

### 4.6 ZIP packing (reuse existing crate + pattern)

**Existing pattern** in `src/application/conversion_worker.rs` lines 208–224:

```rust
fn create_zip(pages: &[(u32, Vec<u8>)]) -> Result<Vec<u8>, DynError> {
    let mut buf = std::io::Cursor::new(Vec::new());
    let mut zip_writer = zip::ZipWriter::new(&mut buf);
    let options = SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (page_num, data) in pages {
        let name = format!("page_{:03}.png", page_num);
        zip_writer.start_file(&name, options)?;
        zip_writer.write_all(data)?;
    }
    zip_writer.finish()?;
    Ok(buf.into_inner())
}
```

**For split:** Add analogous `create_split_zip(parts: &[SplitPdfPart])` in application layer (or small shared `src/application/zip_pack.rs` if avoiding duplication — optional refactor, not required for MVP).

---

### 4.7 `src/application/conversion.rs`

**Extend `Converters`:**

```rust
pub struct Converters {
    // ... existing ...
    pub pdf_text_extractor: Arc<dyn PdfTextExtractor>,
    pub pdf_splitter: Arc<dyn PdfSplitter>,   // ADD
}
```

**New use case** (template: `extract_pdf_text` + ZIP from worker):

```rust
pub async fn split_pdf(
    &self,
    user_id: Uuid,
    file_bytes: &[u8],
    original_filename: &str,
    ranges_spec: &str,
) -> Result<SplitPdfResult, ApplicationError>
```

Flow:

1. Extension guard: `.pdf` only
2. `pdf_info = self.validators.pdf.validate(file_bytes)?`
3. `ranges = parse_page_ranges(ranges_spec).map_err(InvalidFile)?`
4. Guard: `ranges.is_empty()` or `ranges.len() > 50`
5. `validate_ranges_against_page_count(&ranges, pdf_info.page_count)?`
6. `job_id = Uuid::new_v4()`
7. `save_input(user_id, job_id, JobType::SplitPdf, "pdf", file_bytes)`
8. `input_path = storage.input_relative_path(...)`
9. `start = Instant::now()`
10. `parts = spawn_blocking(|| pdf_splitter.split(file_bytes, &ranges))`
11. `zip_bytes = create_split_zip(&parts)?`
12. `save_output(job_id, JobType::SplitPdf, &zip_bytes)`
13. Create job `status = Done`, `output_file`, `duration_ms`
14. `job_repo.create_job(&job)`
15. `ActivityLog::split_pdf(...)`
16. Return `SplitPdfResult { job_id, page_count, part_count: parts.len(), input_size_bytes, zip_size_bytes, download_url, ranges: normalized }`

**`download_converted_file`** — add content-type arm:

```rust
JobType::PdfToImage | JobType::SplitPdf => "application/zip",
```

---

### 4.8 `src/application/error.rs`

No new variant. Map:

- Range parse/validation → `InvalidFile("Invalid ranges: ...")`
- lopdf split failures → `InvalidFile("Failed to split PDF: ...")` or `Unexpected`
- No 503 path (pure in-process Rust)

---

### 4.9 `src/application/conversion_worker.rs`

Add guard:

```rust
JobType::SplitPdf => Err("SplitPdf jobs are processed synchronously".into()),
```

---

### 4.10 `src/presentation/handlers/conversion.rs`

**New handler** (mirror `upload_compress_pdf` — single file + extra field, 200 OK):

```rust
pub async fn upload_split_pdf(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError>
```

**New helper** (mirror `read_compress_pdf_upload`):

```rust
async fn read_split_pdf_upload(
    multipart: &mut Multipart,
) -> Result<(Vec<u8>, String, String), AppError>
// fields: "file" (required), "ranges" (required)
```

---

### 4.11 `src/presentation/dto/conversion.rs`

```rust
#[derive(Debug, ToSchema)]
#[schema(title = "SplitPdfRequest", description = "Multipart upload: single PDF `file` + `ranges` (1-based page ranges)")]
pub struct SplitPdfRequest {
    #[schema(value_type = String, format = Binary)]
    pub file: String,

    #[schema(value_type = String, example = "1-3,5,7-9")]
    pub ranges: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(title = "SplitPdfResponse", description = "Hasil split PDF — statistik dan download URL untuk ZIP")]
pub struct SplitPdfResponse {
    pub job_id: uuid::Uuid,
    pub page_count: usize,
    pub part_count: usize,
    pub input_size_bytes: u64,
    pub zip_size_bytes: u64,
    pub download_url: String,
    pub ranges: Vec<String>,
}
```

---

### 4.12 `src/presentation/router.rs`

```rust
.route("/api/v1/tools/split-pdf", post(conversion::upload_split_pdf))
```

---

### 4.13 `src/presentation/openapi.rs`

- Add `conversion::upload_split_pdf` to `paths(...)`
- Add `SplitPdfRequest`, `SplitPdfResponse`, `ApiResponse<SplitPdfResponse>` to schemas
- PDF Tools tag already mentions split (line 96)

---

### 4.14 `src/lib.rs`

```rust
use self::infrastructure::lopdf_pdf_splitter::LopdfPdfSplitter;
// ...
Converters {
    // ...
    pdf_splitter: Arc::new(LopdfPdfSplitter::new()),
}
```

No new env vars required. Optional future caps: `SPLIT_MAX_RANGES` (default 50).

---

### 4.15 `src/domain/activity_log.rs`

```rust
pub fn split_pdf(
    user_id: Uuid,
    job_id: Uuid,
    file_name: &str,
    page_count: usize,
    part_count: usize,
    input_size_bytes: i64,
    zip_size_bytes: i64,
    ranges: &[String],
) -> Self
// action: "split_pdf"
// metadata: { file_name, page_count, part_count, input_size_bytes, zip_size_bytes, ranges }
```

---

### 4.16 `src/infrastructure/unoserver_client.rs`

Add to `from_job_type` (defensive):

```rust
JobType::SplitPdf => ConvertFormat::Pdf,
```

---

## 5. Multipart Contract Proposal

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `file` | binary | Yes | Single PDF to split |
| `ranges` | text | Yes | Comma-separated 1-based inclusive ranges, e.g. `"1-3,5,7-9"` |

Example `curl`:

```bash
curl -X POST /api/v1/tools/split-pdf \
  -H "Authorization: Bearer $TOKEN" \
  -F "file=@document.pdf" \
  -F "ranges=1-3,5,7-9"
```

Validation (mirror `compress_pdf` + range-specific rules in §3.2).

---

## 6. Sync Flow (mirrors `compress_pdf` / `extract_pdf_text`)

```
POST /api/v1/tools/split-pdf
  → validate PDF (PdfValidator)
  → parse & validate ranges against page_count
  → save uploads/{user_id}/{job_id}/input.pdf
  → split in-process (lopdf, spawn_blocking)
  → pack parts into ZIP (zip crate)
  → save outputs/{job_id}/output.zip
  → INSERT conversion_jobs (status=done, output_file set)
  → activity_log (split_pdf)
  → 200 OK SplitPdfResponse
```

**Job record:**

- `job_type`: `split_pdf`
- `status`: `done`
- `input_file`: `uploads/{user_id}/{job_id}/input.pdf`
- `output_file`: `outputs/{job_id}/output.zip`
- `duration_ms`: split + zip wall time

**Download:** existing `GET /api/v1/convert/jobs/{id}/download` — `Content-Type: application/zip` (same as `PdfToImage`).

---

## 7. Response Shape Proposal

```json
{
  "success": true,
  "message": "PDF split successfully",
  "data": {
    "job_id": "550e8400-e29b-41d4-a716-446655440000",
    "page_count": 10,
    "part_count": 3,
    "input_size_bytes": 2500000,
    "zip_size_bytes": 2400000,
    "ranges": ["1-3", "5", "7-9"],
    "download_url": "/api/v1/convert/jobs/550e8400-e29b-41d4-a716-446655440000/download"
  }
}
```

HTTP **200 OK** (not 202).

| Field | Source | Notes |
|-------|--------|-------|
| `page_count` | `PdfInfo.page_count` | Total pages in source PDF |
| `part_count` | `ranges.len()` after parse | Number of PDFs inside ZIP |
| `input_size_bytes` | upload size | |
| `zip_size_bytes` | output ZIP size | |
| `ranges` | normalized echo | Helps clients verify what was applied |
| `download_url` | same pattern as compress/merge | Relative path |

---

## 8. File-by-File Implementation Checklist

| # | File | Action |
|---|------|--------|
| 1 | `docs/spec-split-pdf.md` | Write spec mirroring `docs/spec-compress-pdf.md` |
| 2 | `src/domain/pdf_splitter.rs` | Create trait + `PageRange` + parse/validate helpers |
| 3 | `src/domain/conversion_job.rs` | Add `SplitPdf` + update 3 methods |
| 4 | `src/infrastructure/lopdf_pdf_splitter.rs` | Implement split via `delete_pages` |
| 5 | `src/infrastructure/mod.rs` | Export module |
| 6 | `src/domain/mod.rs` | Export module |
| 7 | `src/domain/activity_log.rs` | Add `split_pdf()` |
| 8 | `src/application/conversion.rs` | `SplitPdfResult`, `Converters.pdf_splitter`, `split_pdf()`, `create_split_zip`, download content-type |
| 9 | `src/application/conversion_worker.rs` | Sync guard for `SplitPdf` |
| 10 | `src/infrastructure/unoserver_client.rs` | `SplitPdf` in `from_job_type` |
| 11 | `src/presentation/dto/conversion.rs` | `SplitPdfRequest`, `SplitPdfResponse` |
| 12 | `src/presentation/handlers/conversion.rs` | `upload_split_pdf`, `read_split_pdf_upload` |
| 13 | `src/presentation/router.rs` | Route registration |
| 14 | `src/presentation/openapi.rs` | Path + schema registration |
| 15 | `src/lib.rs` | DI wiring |
| 16 | `tests/support/fixtures.rs` | `multipart_split_pdf_body()` helper |
| 17 | `tests/support/mocks.rs` | `MockPdfSplitter` + wire in `conversion_service()` |
| 18 | `tests/support/app.rs` | Wire real `LopdfPdfSplitter` |
| 19 | `tests/conversion_use_cases.rs` | Unit test `split_pdf` with mocks |
| 20 | `tests/api_integration.rs` | Integration tests for endpoint |
| 21 | `tests/openapi_test.rs` | Add `/api/v1/tools/split-pdf` to expected paths |
| 22 | `TASKS.md` | Mark Split PDF done when complete |

**No DB migration** — `job_type` is `TEXT` in PostgreSQL.

**No new `Cargo.toml` dependencies** — `lopdf` and `zip` already present.

---

## 9. Test Plan

### Unit tests — range parser (`src/domain/pdf_splitter.rs`)

| Test | Expected |
|------|----------|
| `"1-3,5,7-9"` | 3 ranges: (1,3), (5,5), (7,9) |
| `"10"` | single (10,10) |
| `"2-2"` | single (2,2) |
| `""` / `"  "` | error |
| `"1-"` / `"a-b"` / `"3-1"` | error |
| Page 11 on 10-page doc | `validate_ranges_against_page_count` error |

### Unit tests — `LopdfPdfSplitter`

| Test | Notes |
|------|-------|
| Split 5-page PDF with `"1-2,4-5"` | 2 parts; part 1 has 2 pages, part 2 has 2 pages |
| Single range `"1-5"` | 1 part, 5 pages |
| Output starts with `%PDF` | valid PDF bytes |
| Merged validator passes each part | `LopPdfValidator` |

Use `tests/support/fixtures.rs::create_pdf_with_pages(n)` — already builds multi-page lopdf PDFs with `page-{index}` markers.

### Unit tests — use case (`tests/conversion_use_cases.rs`)

| Test | Expected |
|------|----------|
| `split_pdf` with mock splitter | `JobStatus::Done`, activity `split_pdf`, output path ends `.zip` |
| Non-PDF extension | `InvalidFile` |
| Invalid ranges | `InvalidFile` |
| Missing ranges (handler level) | `400 RANGES_REQUIRED` |

### Integration tests (`tests/api_integration.rs`)

| Test | Expected |
|------|----------|
| `POST /api/v1/tools/split-pdf` without token | 401 |
| Valid PDF + `"1-2,3"` on 3-page fixture | 200, `part_count == 2`, `download_url` present |
| Download ZIP | 200, `Content-Type: application/zip`, valid ZIP magic (`PK`) |
| Unzip and verify PDF count | 2 files, page counts match ranges |
| Non-PDF upload | 400 `INVALID_FILE` |
| Range exceeds page count | 400 `INVALID_RANGES` or `INVALID_FILE` |
| OpenAPI path registered | `tests/openapi_test.rs` |

### Fixtures to add (`tests/support/fixtures.rs`)

```rust
pub fn multipart_split_pdf_body(
    filename: &str,
    pdf_bytes: &[u8],
    ranges: &str,
) -> (String, Vec<u8>)
```

Mirror `multipart_pdf_body` + add `ranges` text field (like compress `level` field).

### Mock (`tests/support/mocks.rs`)

```rust
pub struct MockPdfSplitter;
impl PdfSplitter for MockPdfSplitter {
    fn split(&self, input: &[u8], ranges: &[PageRange]) -> Result<Vec<SplitPdfPart>, DynError> {
        Ok(ranges.iter().enumerate().map(|(i, r)| SplitPdfPart {
            range: *r,
            bytes: minimal_valid_pdf(), // or tag bytes with range for assertions
        }).collect())
    }
}
```

---

## 10. lopdf 0.40 Split Capabilities

**Confirmed:** `lopdf = "0.40.0"` in `Cargo.toml`. No built-in `Document::split()` — implement via page deletion or selective page copy.

### 10.1 `delete_pages` (recommended MVP)

From `lopdf-0.40.0/src/processor.rs`:

```rust
pub fn delete_pages(&mut self, page_numbers: &[u32]) {
    let pages = self.get_pages();  // BTreeMap<u32, ObjectId> — keys are 1-based
    for page_number in page_numbers {
        if let Some(page) = pages.get(page_number)
            .and_then(|page_id| self.delete_object(*page_id)) {
            // updates Pages tree Count upward
        }
    }
}
```

**After deletion:** always call `prune_objects()` then `renumber_objects()` before `save_to`.

### 10.2 Page numbering

`Document::get_pages()` builds 1-based keys from `page_iter().enumerate()` (`document.rs` lines 526–528). Range validation and `delete_pages` must use the same 1-based convention.

### 10.3 Extract-only alternative (post-MVP)

Copy selected page objects into a new document using merge-pattern object collection (`examples/merge.rs`) — preserves shared resources more cleanly and allows single parse. Defer unless `delete_pages` produces broken output on complex PDFs in testing.

### 10.4 Limitations

| Limitation | Impact |
|------------|--------|
| Bookmarks/outlines | Not updated after split; sub-PDFs may have stale or missing outlines |
| Forms, annotations, embedded files | Best-effort; page-local content usually preserved |
| Encrypted PDF | Must reject upfront (validator) |
| Re-parse per range (MVP) | CPU cost scales with range count × PDF parse time |
| Memory | Each `load_mem` holds full document; large PDF + many ranges → monitor |

---

## 11. Risks & Open Questions

| # | Risk / Question | Recommendation |
|---|-----------------|----------------|
| 1 | **Invalid ranges** (out of bounds, `start > end`, bad syntax) | Parse in domain; return `400 INVALID_RANGES` / `InvalidFile` with clear message |
| 2 | **Empty ranges field** | Require at least one segment; `400 RANGES_REQUIRED` |
| 3 | **Encrypted PDF** | Already rejected by `LopPdfValidator` → 400 |
| 4 | **Overlapping ranges** | Allow; document that pages may appear in multiple parts |
| 5 | **Uncovered pages** | Allow gaps; do not require full coverage for MVP |
| 6 | **CPU / memory** | `spawn_blocking`; cap ranges at 50; existing upload size cap bounds input |
| 7 | **One PDF per page mode** | Not MVP; user lists all pages or add `mode=per_page` later |
| 8 | **ZIP helper duplication** | Copy `create_zip` pattern from worker into application (minimal) or extract shared util |
| 9 | **Complex PDF fidelity** | Integration-test with multi-page fixture; if `delete_pages` fails quality bar, switch to extract-only approach |
| 10 | **1-based vs 0-based confusion** | Document prominently; differs from merge `order` field semantics |

---

## 12. Pattern Cross-Reference Summary

| Concern | Copy from |
|---------|-----------|
| Sync one-shot endpoint | `compress_pdf` / `upload_compress_pdf` |
| Single-file multipart + extra field | `read_compress_pdf_upload` (`file` + `level`) → `file` + `ranges` |
| Domain trait + infra impl | `PdfMerger` / `LopdfPdfMerger` |
| Pure Rust PDF ops | `LopdfPdfMerger`, `LopPdfValidator` |
| PDF validation | `LopPdfValidator` / `PdfValidator` |
| Job Done immediately | `compress_pdf` / `extract_pdf_text` |
| ZIP output + extension | `JobType::PdfToImage` → `"zip"`; `ConversionWorker::create_zip` |
| Download content-type | `PdfToImage` → `application/zip` |
| Activity logging | `ActivityLog::compress_pdf` |
| OpenAPI registration | `CompressPdfRequest/Response` pattern |
| Test mocks | `MockPdfMerger` → `MockPdfSplitter` |
| Worker exclusion | `ExtractPdfText` sync guard in `conversion_worker.rs` |
| Storage input path | `compress_pdf` / `extract_pdf_text` (`save_input` single file) |
| Multi-page test fixtures | `create_pdf_with_pages(n)` in `tests/support/fixtures.rs` |

---

## 13. Spec Template

Create `docs/spec-split-pdf.md` following `docs/spec-compress-pdf.md` sections:

1. Objective / user story / success criteria
2. Tech stack (lopdf 0.40 + zip 2, no new deps)
3. Multipart contract table (`file` + `ranges`)
4. Range format grammar and examples
5. Project structure (file tree)
6. Code style snippets (trait, use case, handler, ZIP packing)
7. Testing strategy
8. Boundaries (validate magic bytes, reject encrypted, max 50 ranges, 1-based pages)
9. Success criteria checklist
