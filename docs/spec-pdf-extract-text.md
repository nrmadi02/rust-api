# Spec: PDF Extract Text — MVP 3

## Objective

Implementasi endpoint `POST /api/v1/tools/pdf-extract-text` yang mengekstrak teks mentah dari sebuah file PDF. Endpoint bersifat **synchronous** — upload, validate, extract, save, return download URL dan statistik dalam satu request.

**User story**: Sebagai user, saya ingin mengekstrak teks dari PDF saya sebagai plain text untuk indexing / OCR pipeline.

**Success criteria**:
- Endpoint menerima multipart upload satu file PDF (field `file`)
- Ekstraksi dijalankan sinkron via `lopdf` (pure Rust, no new deps)
- Response berisi: job_id, page_count, char_count, byte_count, download_url, text_preview (opsional)
- File hasil tersimpan di storage: `outputs/{job_id}/output.txt`
- File asli tersimpan di storage: `uploads/{user_id}/{job_id}/input.pdf`
- ConversionJob record dibuat dengan status `Done` langsung (synchronous completion)
- Download via existing `GET /api/v1/convert/jobs/{id}/download` dengan `Content-Type: text/plain; charset=utf-8`
- Auth required (JWT bearer)

## Tech Stack

- **Rust 2024 edition** (sesuai `Cargo.toml`)
- **Axum 0.8** — multipart, routing, handler
- **lopdf 0.40** — extraction engine (`Document::extract_text`) + PDF validation — already in deps
- **SQLx + PostgreSQL** — ConversionJob persistence
- **utoipa 5** — OpenAPI documentation
- **No new crate dependencies**

## Commands

```bash
Build:     cargo build
Check:     cargo check
Test:      cargo test
Format:    cargo fmt
Run:       cargo run
```

## Project Structure

```
src/
├── domain/
│   ├── pdf_text_extractor.rs       ← NEW: trait PdfTextExtractor + ExtractedPdfText
│   ├── conversion_job.rs           ← MODIFY: add ExtractPdfText to JobType
│   ├── activity_log.rs             ← MODIFY: add extract_pdf_text factory
│   └── mod.rs                      ← MODIFY: export pdf_text_extractor
├── infrastructure/
│   ├── lopdf_pdf_text_extractor.rs ← NEW: LopdfPdfTextExtractor via Document::extract_text
│   ├── unoserver_client.rs         ← MODIFY: ExtractPdfText in from_job_type (defensive)
│   └── mod.rs                      ← MODIFY: export lopdf_pdf_text_extractor
├── application/
│   ├── conversion.rs               ← MODIFY: ExtractPdfTextResult + Converters.pdf_text_extractor + extract_pdf_text()
│   └── conversion_worker.rs        ← MODIFY: sync guard for ExtractPdfText
├── presentation/
│   ├── handlers/conversion.rs      ← MODIFY: upload_extract_pdf_text handler
│   ├── dto/conversion.rs           ← MODIFY: ExtractPdfTextRequest/Response
│   ├── router.rs                   ← MODIFY: /api/v1/tools/pdf-extract-text route
│   └── openapi.rs                  ← MODIFY: path + schema registration
├── lib.rs                          ← MODIFY: wire LopdfPdfTextExtractor into DI
```

## Code Style

Mengikuti pola `PdfMerger` / `LopdfPdfMerger` dan `compress_pdf` / `merge_pdf` yang sudah ada.

```rust
// Domain trait — domain/pdf_text_extractor.rs
type DynError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug, Clone)]
pub struct ExtractedPdfText {
    pub text: String,
    pub page_count: usize,
}

pub trait PdfTextExtractor: Send + Sync {
    fn extract(&self, input: &[u8]) -> Result<ExtractedPdfText, DynError>;
}
```

```rust
// Infrastructure — lopdf_pdf_text_extractor.rs
pub struct LopdfPdfTextExtractor;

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

```rust
// Application — extract_pdf_text method
pub async fn extract_pdf_text(
    &self,
    user_id: Uuid,
    file_bytes: &[u8],
    original_filename: &str,
) -> Result<ExtractPdfTextResult, ApplicationError>
// Flow: validate → save input → extract (spawn_blocking) → save output → create job(Done) → log activity → return
```

## Testing Strategy

- **Unit test** (`src/infrastructure/lopdf_pdf_text_extractor.rs`): extract text from fixture PDF (multi-page, order preserved)
- **Unit test** (`tests/conversion_use_cases.rs`): `extract_pdf_text` use case with `MockPdfTextExtractor` — assert `JobStatus::Done`, activity log `extract_pdf_text`, output path ends `.txt`, text_preview present when small
- **Integration test** (`tests/api_integration.rs`): `POST /api/v1/tools/pdf-extract-text` — 401 without token, 200 with valid PDF, download content-type `text/plain`, non-PDF → 400
- **OpenAPI test** (`tests/openapi_test.rs`): path registered

## Boundaries

- **Always**: Validate magic bytes (`%PDF`) + reject encrypted PDF via `PdfValidator` before extraction
- **Always**: Validate file size ≤ `MAX_UPLOAD_SIZE_MB`
- **Always**: Use `spawn_blocking` for CPU-bound text extraction
- **Always**: Cap `text_preview` at 4096 chars; omit field when exceeded
- **Scanned/image-only PDF** → return 200 with `char_count: 0` + empty `.txt` (documented, not an error)
- **Ask first**: Adding new crate dependencies (should be none)
- **Never**: Skip PDF validation
- **Never**: Inline full extracted text in JSON (preview only)

## Success Criteria

1. `POST /api/v1/tools/pdf-extract-text` accepts multipart with a single `file` field
2. Returns 200 with JSON: `{ job_id, page_count, char_count, byte_count, download_url, text_preview? }`
3. Extracted text downloadable via existing `GET /api/v1/convert/jobs/{id}/download` with `text/plain`
4. Auth required (no token → 401)
5. `cargo check` passes
6. OpenAPI docs updated at `/scalar`

## Open Questions

- None at this time. Semantic already resolved by `docs/explorer-findings-pdf-extract-text.md`.
