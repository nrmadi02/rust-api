# Explorer Findings: PDF Text Extract (`POST /api/v1/tools/pdf-extract-text`)

> Research-only artifact for MVP 3. Maps existing patterns from Compress PDF + Merge PDF to a synchronous single-file text extraction endpoint.
>
> **Date:** 2026-08-08 · **lopdf:** 0.40.0 (already in `Cargo.toml`)

---

## 1. Goal (from TASKS.md)

- Extract raw text from a PDF upload
- Useful for indexing / OCR pipeline input
- **Synchronous flow** like Compress PDF: upload → process → save → return stats + `download_url` in one request (job status `Done` immediately)
- Download via existing `GET /api/v1/convert/jobs/{id}/download`

---

## 2. Recommended Architecture

```
Client ──POST /api/v1/tools/pdf-extract-text (multipart)──► Handler
         │                                                    │
         │                              read_uploaded_file (reuse compress helper)
         │                                                    ▼
         │                              ConversionService::extract_pdf_text (mirror compress_pdf)
         │                                   validate PDF (PdfValidator)
         │                                   save input
         │                                   PdfTextExtractor::extract (LopdfPdfTextExtractor)
         │                                   save output.txt + create job(Done) + activity log
         ▼
   200 OK ExtractPdfTextResponse { job_id, page_count, char_count, byte_count, download_url, text_preview? }
```

| Layer | New / Modified | Responsibility |
|-------|----------------|----------------|
| **Domain** | `pdf_text_extractor.rs` (NEW) | `PdfTextExtractor` trait + `ExtractedPdfText` result struct |
| **Domain** | `conversion_job.rs` | Add `ExtractPdfText` to `JobType` (+ `output_extension`, `is_valid_input`, `default_input_extension`) |
| **Domain** | `activity_log.rs` | `extract_pdf_text(...)` factory |
| **Infrastructure** | `lopdf_pdf_text_extractor.rs` (NEW) | `LopdfPdfTextExtractor` via `Document::extract_text` |
| **Application** | `conversion.rs` | `ExtractPdfTextResult`, `Converters.pdf_text_extractor`, `extract_pdf_text()` |
| **Application** | `error.rs` | No new variant (use `InvalidFile` / `Unexpected`) |
| **Application** | `conversion_worker.rs` | Sync guard for `ExtractPdfText` |
| **Presentation** | handlers, dto, router, openapi | Handler + DTOs + route registration |
| **lib.rs** | DI wiring | `LopdfPdfTextExtractor` in `Converters` |
| **config/env.rs** | Optional | `TEXT_PREVIEW_MAX_CHARS` (default 0 = disabled, or 4096) |

**Engine choice:** **lopdf 0.40 pure Rust — no new crates.** `Document::extract_text(&[u32])` is a first-class API (see §10). Only recommend an external crate if OCR or Poppler-quality extraction is required (see §10.4).

**Sync vs async trait:** Mirror `PdfMerger` / `ImageToPdfConverter` — sync `fn extract`. Application method stays `async` for storage/DB I/O; call extractor via `tokio::task::spawn_blocking` for CPU-bound decode on large PDFs.

**JobType name decision:** **`ExtractPdfText`** (serde: `extract_pdf_text`). Matches the MVP 3 tool naming convention (`CompressPdf`, `MergePdf` — verb + object). Alternative `PdfExtractText` mirrors the URL slug order but breaks consistency with sibling tools; not recommended.

**Output format decision:** **`.txt` plain UTF-8**, not JSON. TASKS.md specifies "raw text" for indexing/OCR. JSON wrapping adds no value for the primary use case; per-page structure can be a post-MVP optional query param or separate endpoint.

---

## 3. Exact Signatures to Touch

### 3.1 `src/domain/conversion_job.rs`

**Add variant:**

```rust
pub enum JobType {
    // ... existing ...
    CompressPdf,
    MergePdf,
    ExtractPdfText,   // ADD
}
```

**`output_extension`** — add arm:

```rust
JobType::ExtractPdfText => "txt",
// existing PDF outputs unchanged
JobType::WordToPdf | JobType::ImageToPdf | JobType::CompressPdf | JobType::MergePdf => "pdf",
```

**`is_valid_input`** — add alongside other PDF inputs:

```rust
JobType::PdfToWord | JobType::PdfToImage | JobType::PdfToExcel
    | JobType::PdfToPpt | JobType::CompressPdf | JobType::MergePdf
    | JobType::ExtractPdfText => extension.eq_ignore_ascii_case("pdf"),
```

**`default_input_extension`** — add:

```rust
JobType::PdfToWord | ... | JobType::CompressPdf | JobType::MergePdf
    | JobType::ExtractPdfText => "pdf",
```

No changes to `ConversionJobRepository` trait or `ConversionJob` struct fields.

---

### 3.2 `src/domain/pdf_text_extractor.rs` (NEW — mirror `pdf_merger.rs`)

```rust
type DynError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug, Clone)]
pub struct ExtractedPdfText {
    pub text: String,
    pub page_count: usize,
}

pub trait PdfTextExtractor: Send + Sync {
    /// Extract all extractable text from PDF bytes.
    fn extract(&self, input: &[u8]) -> Result<ExtractedPdfText, DynError>;
}
```

Application-layer result (mirror `CompressPdfResult`):

```rust
pub struct ExtractPdfTextResult {
    pub job_id: Uuid,
    pub page_count: usize,
    pub char_count: usize,
    pub byte_count: u64,
    pub download_url: String,
    pub text_preview: Option<String>,  // populated when char_count <= preview threshold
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

pub trait PdfValidator: Send + Sync {
    fn validate(&self, bytes: &[u8]) -> Result<PdfInfo, PdfValidationError>;
}
```

Single-file flow validates once before extraction. Encrypted PDFs rejected by `LopPdfValidator` (`doc.is_encrypted()`).

---

### 3.4 `src/domain/storage.rs` (no new methods)

Reuse existing single-file input/output paths (same as compress):

```rust
async fn save_input(
    &self,
    user_id: Uuid,
    job_id: Uuid,
    job_type: JobType,
    extension: &str,
    data: &[u8],
) -> StorageResult<StoredPaths>;
// => uploads/{user_id}/{job_id}/input.pdf

async fn save_output(
    &self,
    job_id: Uuid,
    job_type: JobType,
    data: &[u8],
) -> StorageResult<PathBuf>;
// => outputs/{job_id}/output.txt  (via JobType::ExtractPdfText.output_extension())
```

**Storage paths:**

| Artifact | Relative path |
|----------|---------------|
| Input PDF | `uploads/{user_id}/{job_id}/input.pdf` |
| Output text | `outputs/{job_id}/output.txt` |

No multi-file `pdfs/` subdir needed (unlike merge).

---

### 3.5 `src/infrastructure/lopdf_pdf_text_extractor.rs` (NEW — mirror `lopdf_pdf_merger.rs`)

```rust
pub struct LopdfPdfTextExtractor;

impl LopdfPdfTextExtractor {
    pub fn new() -> Self { Self }
}

impl PdfTextExtractor for LopdfPdfTextExtractor {
    fn extract(&self, input: &[u8]) -> Result<ExtractedPdfText, DynError> {
        let doc = Document::load_mem(input)?;
        let page_count = doc.get_pages().len();
        let page_numbers: Vec<u32> = doc.get_pages().keys().copied().collect();
        let text = if page_numbers.is_empty() {
            String::new()
        } else {
            doc.extract_text(&page_numbers)?
        };
        Ok(ExtractedPdfText { text, page_count })
    }
}
```

Key lopdf APIs:

| API | Location | Purpose |
|-----|----------|---------|
| `Document::load_mem(&[u8])` | `reader.rs` | Parse input |
| `Document::get_pages() -> BTreeMap<u32, ObjectId>` | `document.rs` | Page count + 1-based page numbers |
| `Document::extract_text(&[u32]) -> Result<String>` | `parser_aux.rs` | Concatenate text from pages |
| `Document::extract_text_chunks(&[u32]) -> Vec<Result<String>>` | `parser_aux.rs` | Per-chunk extraction (font/encoding boundaries) |
| `Document::get_page_content(page_id)` | `document.rs` | Raw content stream bytes |
| `Document::decode_text(encoding, bytes)` | `document.rs` | Low-level encoding decode |
| `decode_text_string(obj)` | `common_data_structures` | PDF string object decode |
| `Content::decode` / `Operation` (`Tj`, `TJ`, `Tf`, `ET`) | `content` module | Content stream parsing |

Page numbers passed to `extract_text` are **1-based** (confirmed in lopdf `tests/extract_test.rs` and `parser_aux.rs` tests using `&[1]`, `&[1, 2]`).

---

### 3.6 `src/application/conversion.rs`

**Extend `Converters`:**

```rust
pub struct Converters {
    pub uno: Arc<dyn UnoConverter>,
    pub image_to_pdf: Arc<dyn ImageToPdfConverter>,
    pub pdf_to_image: Arc<dyn PdfToImageConverter>,
    pub pdf_compressor: Arc<dyn PdfCompressor>,
    pub pdf_merger: Arc<dyn PdfMerger>,
    pub pdf_text_extractor: Arc<dyn PdfTextExtractor>,   // ADD
}
```

**New use case** (template: `compress_pdf` — single file, sync completion):

```rust
pub async fn extract_pdf_text(
    &self,
    user_id: Uuid,
    file_bytes: &[u8],
    original_filename: &str,
) -> Result<ExtractPdfTextResult, ApplicationError>
```

Flow:

1. Extension guard: `.pdf` only → else `InvalidFile`
2. `pdf_info = self.validators.pdf.validate(file_bytes)?`
3. `job_id = Uuid::new_v4()`
4. `save_input(user_id, job_id, JobType::ExtractPdfText, "pdf", file_bytes)`
5. `input_path = storage.input_relative_path(user_id, job_id, "pdf")`
6. `start = Instant::now()`
7. `extracted = spawn_blocking(|| pdf_text_extractor.extract(file_bytes))`
8. Encode text as UTF-8 bytes (`extracted.text.as_bytes()`)
9. `save_output(job_id, JobType::ExtractPdfText, text_bytes)`
10. Create job `status = Done`, `output_file = output_relative`, `duration_ms`
11. `job_repo.create_job(&job)`
12. `ActivityLog::extract_pdf_text(...)`
13. Compute `char_count = extracted.text.chars().count()`, `byte_count = text_bytes.len() as u64`
14. Optional `text_preview`: if `char_count <= PREVIEW_MAX` (e.g. 4096), include truncated text
15. Return `ExtractPdfTextResult { job_id, page_count: pdf_info.page_count, char_count, byte_count, download_url, text_preview }`

**`download_converted_file`** — add content-type arm:

```rust
JobType::ExtractPdfText => "text/plain; charset=utf-8",
```

---

### 3.7 `src/application/error.rs`

No new variant required. Map:

- Validation errors → existing `From<PdfValidationError>`
- lopdf parse/extract failures → `InvalidFile("Failed to extract text: ...")` or `Unexpected`
- Empty/corrupt PDF → caught by validator before extract

Unlike compress, **no 503 path** — pure in-process Rust, no external binary.

---

### 3.8 `src/application/conversion_worker.rs`

Add guard (mirror `CompressPdf` / `MergePdf`):

```rust
JobType::ExtractPdfText => {
    Err("ExtractPdfText jobs are processed synchronously".into())
}
```

---

### 3.9 `src/presentation/handlers/conversion.rs`

**New handler** (mirror `upload_compress_pdf` — single file, 200 OK):

```rust
pub async fn upload_extract_pdf_text(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError>
```

Reuse existing helper:

```rust
async fn read_uploaded_file(multipart: &mut Multipart) -> Result<(Vec<u8>, String), AppError>
// field name: "file" — identical to compress minus `level` field
```

No new multipart reader needed.

---

### 3.10 `src/presentation/dto/conversion.rs`

```rust
#[derive(Debug, ToSchema)]
#[schema(title = "ExtractPdfTextRequest", description = "Multipart upload: single PDF `file`")]
pub struct ExtractPdfTextRequest {
    #[schema(value_type = String, format = Binary)]
    pub file: String,
}

#[derive(Debug, Serialize, ToSchema)]
#[schema(title = "ExtractPdfTextResponse", description = "Hasil ekstraksi teks — statistik dan download URL")]
pub struct ExtractPdfTextResponse {
    pub job_id: uuid::Uuid,
    pub page_count: usize,
    pub char_count: usize,
    pub byte_count: u64,
    pub download_url: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text_preview: Option<String>,
}
```

---

### 3.11 `src/presentation/router.rs`

Add alongside compress/merge routes:

```rust
.route(
    "/api/v1/tools/pdf-extract-text",
    post(conversion::upload_extract_pdf_text),
)
```

---

### 3.12 `src/presentation/openapi.rs`

- Add `conversion::upload_extract_pdf_text` to `paths(...)`
- Add `ExtractPdfTextRequest`, `ExtractPdfTextResponse`, `ApiResponse<ExtractPdfTextResponse>` to `components(schemas(...))`

---

### 3.13 `src/lib.rs`

Wire extractor in `Converters`:

```rust
use self::infrastructure::lopdf_pdf_text_extractor::LopdfPdfTextExtractor;
// ...
Converters {
    // ...
    pdf_text_extractor: Arc::new(LopdfPdfTextExtractor::new()),
}
```

No new required env vars. Optional: `TEXT_PREVIEW_MAX_CHARS` (default `4096`; set `0` to disable inline preview).

---

### 3.14 `src/config/env.rs`

No changes strictly required. Optional:

```rust
pub text_preview_max_chars: usize,  // default 4096, 0 = disabled
```

---

### 3.15 `src/domain/activity_log.rs`

Add factory (mirror `compress_pdf`):

```rust
pub fn extract_pdf_text(
    user_id: Uuid,
    job_id: Uuid,
    file_name: &str,
    page_count: usize,
    char_count: usize,
    byte_count: i64,
    input_size_bytes: i64,
) -> Self
// action: "extract_pdf_text"
// metadata: { file_name, page_count, char_count, byte_count, input_size_bytes }
```

---

### 3.16 `src/domain/mod.rs` + `src/infrastructure/mod.rs`

```rust
pub mod pdf_text_extractor;           // domain
pub mod lopdf_pdf_text_extractor;     // infrastructure
```

---

### 3.17 `src/infrastructure/unoserver_client.rs`

Add to `from_job_type` (defensive):

```rust
JobType::ExtractPdfText => ConvertFormat::Pdf,
```

---

## 4. Multipart Contract Proposal

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `file` | binary | Yes | Single PDF file |

Example `curl`:

```bash
curl -X POST /api/v1/tools/pdf-extract-text \
  -H "Authorization: Bearer $TOKEN" \
  -F "file=@document.pdf"
```

Validation rules (mirror `compress_pdf`):

- Exactly one PDF via `file` field
- Extension `.pdf` + `PdfValidator` (magic bytes `%PDF`, size ≤ `MAX_UPLOAD_SIZE_MB`, not encrypted, readable)
- No extra form fields for MVP

---

## 5. Sync Flow (mirrors `compress_pdf`)

```
POST /api/v1/tools/pdf-extract-text
  → validate PDF
  → save input to uploads/{user_id}/{job_id}/input.pdf
  → extract text in-process (lopdf, spawn_blocking)
  → save outputs/{job_id}/output.txt
  → INSERT conversion_jobs (status=done, output_file set)
  → activity_log (extract_pdf_text)
  → 200 OK ExtractPdfTextResponse
```

**Job record:**

- `job_type`: `extract_pdf_text`
- `status`: `done` (NOT draft/queued)
- `input_file`: `uploads/{user_id}/{job_id}/input.pdf`
- `output_file`: `outputs/{job_id}/output.txt`
- `duration_ms`: extraction wall time

**Download:** existing `GET /api/v1/convert/jobs/{id}/download` — `Content-Type: text/plain; charset=utf-8`.

---

## 6. Response Shape Proposal

Primary pattern: **downloadable artifact + summary stats** (consistent with compress/merge — no inline binary in JSON).

```json
{
  "success": true,
  "message": "PDF text extracted successfully",
  "data": {
    "job_id": "550e8400-e29b-41d4-a716-446655440000",
    "page_count": 12,
    "char_count": 8453,
    "byte_count": 8461,
    "download_url": "/api/v1/convert/jobs/550e8400-e29b-41d4-a716-446655440000/download",
    "text_preview": "First paragraph of extracted text..."
  }
}
```

| Field | Source | Notes |
|-------|--------|-------|
| `page_count` | `PdfInfo.page_count` from validator | Total pages in PDF |
| `char_count` | `extracted.text.chars().count()` | Unicode scalar count |
| `byte_count` | UTF-8 output file size | Useful for storage/billing |
| `download_url` | Same pattern as compress/merge | Relative path |
| `text_preview` | Optional, omitted when large | Include when `char_count <= TEXT_PREVIEW_MAX_CHARS` (recommend 4096). Helps quick API inspection without download; omit for large docs to keep response bounded. |

HTTP **200 OK** (not 202).

**Why not inline full text?** Large PDFs can produce multi-MB strings; compress/merge never inline output bytes. Preview covers the "small doc" convenience case.

**Why `.txt` not JSON?** Indexing/OCR pipelines expect plain text. Per-page JSON (`[{page:1,text:"..."}]`) is a reasonable post-MVP extension via `?format=pages` or a separate endpoint — not needed for MVP raw-text goal.

---

## 7. File-by-File Implementation Checklist

| # | File | Action |
|---|------|--------|
| 1 | `docs/spec-pdf-extract-text.md` | Write spec mirroring `docs/spec-compress-pdf.md` |
| 2 | `src/domain/pdf_text_extractor.rs` | Create trait + `ExtractedPdfText` |
| 3 | `src/domain/conversion_job.rs` | Add `ExtractPdfText` + update 3 methods |
| 4 | `src/infrastructure/lopdf_pdf_text_extractor.rs` | Implement via `Document::extract_text` |
| 5 | `src/infrastructure/mod.rs` | Export module |
| 6 | `src/domain/mod.rs` | Export module |
| 7 | `src/domain/activity_log.rs` | Add `extract_pdf_text()` |
| 8 | `src/application/conversion.rs` | `ExtractPdfTextResult`, `Converters.pdf_text_extractor`, `extract_pdf_text()` |
| 9 | `src/application/conversion.rs` | Add `ExtractPdfText` to download content-type match |
| 10 | `src/application/conversion_worker.rs` | Sync guard for `ExtractPdfText` |
| 11 | `src/infrastructure/unoserver_client.rs` | `ExtractPdfText` in `from_job_type` |
| 12 | `src/presentation/dto/conversion.rs` | `ExtractPdfTextRequest`, `ExtractPdfTextResponse` |
| 13 | `src/presentation/handlers/conversion.rs` | `upload_extract_pdf_text` |
| 14 | `src/presentation/router.rs` | Route registration |
| 15 | `src/presentation/openapi.rs` | Path + schema registration |
| 16 | `src/lib.rs` | DI wiring |
| 17 | `src/config/env.rs` | Optional `TEXT_PREVIEW_MAX_CHARS` |
| 18 | `tests/support/fixtures.rs` | `multipart_extract_pdf_text_body()` helper |
| 19 | `tests/support/mocks.rs` | `MockPdfTextExtractor` + wire in `conversion_service()` |
| 20 | `tests/support/app.rs` | Wire real `LopdfPdfTextExtractor` |
| 21 | `tests/conversion_use_cases.rs` | Unit test `extract_pdf_text` with mocks |
| 22 | `tests/api_integration.rs` | Integration tests for endpoint |
| 23 | `tests/openapi_test.rs` | Add `/api/v1/tools/pdf-extract-text` to expected paths |
| 24 | `TASKS.md` | Mark PDF Text Extract done when complete |

**No DB migration** — `job_type` is `TEXT` in PostgreSQL.

**No new `Cargo.toml` dependencies** — lopdf 0.40.0 already present.

---

## 8. Test Plan

### Unit tests

| Test | Location | Notes |
|------|----------|-------|
| `LopdfPdfTextExtractor` extracts text from fixture PDF | `src/infrastructure/lopdf_pdf_text_extractor.rs` or `tests/` | Use `fixtures::create_pdf_with_pages(2)` — each page has `page-{index}` via `Tj`; assert text contains both markers |
| Multi-page order | same | `extract_text(&[1,2])` preserves page order |
| Empty text on image-only PDF | same | PDF with no text operators → `char_count == 0`, still 200 |
| Encrypted PDF rejected | validator test (existing) | `LopPdfValidator` |
| `extract_pdf_text` use case | `tests/conversion_use_cases.rs` | Mock extractor + storage; assert `JobStatus::Done`, activity log `extract_pdf_text`, output path ends in `.txt` |
| Non-PDF extension rejected | use case test | `InvalidFile` |
| `text_preview` included when small | use case test | Mock returns short string; assert preview present |

### Integration tests (`tests/api_integration.rs`)

| Test | Expected |
|------|----------|
| `POST /api/v1/tools/pdf-extract-text` without token | 401 |
| Upload valid text PDF | 200, `page_count >= 1`, `char_count > 0`, `download_url` present |
| Download extracted file | 200, `Content-Type: text/plain`, body contains expected text |
| Upload non-PDF | 400 `INVALID_FILE` |
| OpenAPI path registered | `tests/openapi_test.rs` |

### Fixtures to add (`tests/support/fixtures.rs`)

```rust
pub fn multipart_extract_pdf_text_body(
    filename: &str,
    pdf_bytes: &[u8],
) -> (String, Vec<u8>)
```

Mirror `multipart_pdf_body` (single `file` field, no `level`).

### Mock (`tests/support/mocks.rs`)

```rust
pub struct MockPdfTextExtractor;
impl PdfTextExtractor for MockPdfTextExtractor {
    fn extract(&self, input: &[u8]) -> Result<ExtractedPdfText, DynError> {
        Ok(ExtractedPdfText {
            text: format!("%mock-extracted%\n{}", String::from_utf8_lossy(input)),
            page_count: 1,
        })
    }
}
```

---

## 9. lopdf 0.40 Text Extraction Capabilities

**Confirmed in `Cargo.toml`:** `lopdf = "0.40.0"`. No `pdf-extract` or other text crates present.

### 9.1 High-level API

```rust
let doc = Document::load_mem(bytes)?;
let pages: Vec<u32> = doc.get_pages().keys().copied().collect();
let text = doc.extract_text(&pages)?;  // 1-based page numbers
```

`extract_text` internally:

1. Resolves page object ID from page number
2. Loads page fonts + encodings (`get_page_fonts`, `get_font_encoding`)
3. Decodes content stream (`get_page_content` → `Content::decode`)
4. Walks operators: `Tf` (font switch), `Tj`/`TJ` (show text), `ET` (append newline)
5. Decodes glyph bytes via `Document::decode_text(encoding, bytes)`
6. Concatenates chunks across requested pages

### 9.2 Encoding support (from `encodings` module + tests)

- Standard PDF encodings: WinAnsi, MacRoman, etc.
- Type1 fonts with built-in encodings
- Type0/CID fonts with **ToUnicode CMaps** (including edge cases — `tests/extract_test.rs` covers empty `bfrange` sections fixed in 0.40)
- Hexadecimal and literal string operands in `Tj`/`TJ`

### 9.3 Useful low-level APIs

| API | Use case |
|-----|----------|
| `extract_text_chunks(&[u32])` | Per-encoding fragments; useful for debugging or future per-page API |
| `get_and_decode_page_content(page_id)` | Inspect raw operations |
| `decode_text_string(&Object)` | Metadata / info dict strings |
| `doc.is_encrypted()` | Already used in validator |

### 9.4 Limitations & when to add a crate

| Limitation | Impact | Mitigation |
|------------|--------|------------|
| **Scanned/image-only PDFs** | `char_count == 0` | Document in API docs; OCR is out of scope for lopdf MVP |
| **Complex layouts** (multi-column, tables) | Text order may not match visual reading order | Acceptable for indexing MVP; Poppler often better |
| **Embedded subset fonts without ToUnicode** | Missing or garbled characters | lopdf logs warning, skips undecodable chunks |
| **Form XObjects / annotations** | Text inside may be missed | MVP extracts page content streams only |
| **Very large PDFs** | CPU + memory on main thread | `spawn_blocking` + existing upload size cap |

**Alternative crates (only if lopdf quality insufficient):**

| Crate | Pros | Cons |
|-------|------|------|
| `pdf-extract` | Poppler-backed, higher fidelity | Requires `libpoppler` system dep; contradicts "no new deps" policy |
| `extractous` | Multiple backends | Heavy; overkill for MVP |
| `pdftotext` (subprocess) | High quality | External binary like Ghostscript; adds 503 unavailable path |

**Recommendation:** Ship MVP with **lopdf only**. Revisit if integration tests against real-world PDF corpus show unacceptable garbling. Tradeoff: zero new dependencies and consistent with merge engine vs extraction quality on exotic fonts.

---

## 10. Risks & Open Questions

| # | Risk / Question | Recommendation |
|---|-----------------|----------------|
| 1 | **Scanned PDF returns empty text** | Return 200 with `char_count: 0` + empty `.txt`; document clearly. Do not treat as error. |
| 2 | **Large text output size** | Bounded by input PDF size cap; no separate text output cap for MVP. Monitor via `byte_count` in response. |
| 3 | **CPU blocking** | Use `spawn_blocking` for extract (mirror merge) |
| 4 | **Preview size in JSON** | Cap at 4096 chars; omit field when exceeded |
| 5 | **Page separators** | lopdf adds `\n` after `ET`; no explicit `--- Page N ---` for MVP. Add optional `page_separator` param post-MVP if indexing needs it. |
| 6 | **UTF-8 normalization** | Store raw extracted `String` as UTF-8; invalid sequences shouldn't occur from lopdf decode |
| 7 | **Per-page extraction API** | Defer; MVP flat `.txt` file. `extract_text_chunks` enables future `?pages=1,3` |
| 8 | **Password-protected PDF** | Already rejected by validator → 400 |
| 9 | **JobType naming** | Use `ExtractPdfText` (consistent with `CompressPdf`, `MergePdf`) |
| 10 | **Content-Type on download** | `text/plain; charset=utf-8` — new match arm required |

---

## 11. Pattern Cross-Reference Summary

| Concern | Copy from |
|---------|-----------|
| Sync one-shot endpoint | `compress_pdf` / `upload_compress_pdf` |
| Single-file multipart | `read_uploaded_file` (compress minus `level`) |
| Domain trait + infra impl | `PdfMerger` / `LopdfPdfMerger` |
| Pure Rust PDF ops | `LopdfPdfMerger`, `LopPdfValidator` |
| PDF validation | `LopPdfValidator` / `PdfValidator` |
| Job Done immediately | `compress_pdf` lines 500–504 |
| Activity logging | `ActivityLog::compress_pdf` |
| OpenAPI registration | `CompressPdfRequest/Response` pattern |
| Test mocks | `MockPdfMerger` → `MockPdfTextExtractor` |
| Worker exclusion | `CompressPdf` sync guard in `conversion_worker.rs` |
| Storage input path | `compress_pdf` (`save_input` single file) |
| Storage output path | `output.{extension}` via `JobType::output_extension()` |
| Download endpoint | Existing `download_converted_file` + content-type match |

---

## 12. Spec Template

Create `docs/spec-pdf-extract-text.md` following `docs/spec-compress-pdf.md` sections:

1. Objective / user story / success criteria
2. Tech stack (lopdf 0.40, no new deps)
3. Multipart contract table (single `file`)
4. Project structure (file tree)
5. Code style snippets (trait, use case, handler)
6. Testing strategy
7. Boundaries (validate magic bytes, reject encrypted, document scanned-PDF empty-text behavior)
8. Success criteria checklist
