# Spec: Split PDF — MVP 3

## Objective

Implementasi endpoint `POST /api/v1/tools/split-pdf` yang memisahkan satu file PDF berdasarkan **page ranges** yang ditentukan user, lalu mengemas hasilnya ke dalam satu file **ZIP**. Endpoint bersifat **synchronous** — upload → validate → process → save → return `download_url` dalam satu request (status job `Done` seketika).

**User story**: Sebagai user, saya ingin memisahkan PDF saya menjadi beberapa bagian berdasarkan nomor halaman (misal `1-3,5,7-9`) dan menerima satu ZIP berisi file-file hasil split.

**Success criteria**:
- Endpoint menerima multipart upload satu file PDF + field `ranges` (comma-separated, 1-based inclusive)
- Proses split dijalankan sinkron via `lopdf` (pure Rust, in-process)
- Output berupa ZIP berisi satu PDF per range segment
- Response berisi: job_id, page_count, part_count, input_size_bytes, zip_size_bytes, ranges (normalized), download_url
- File hasil tersimpan di storage: `outputs/{job_id}/output.zip`
- File asli tersimpan di storage: `uploads/{user_id}/{job_id}/input.pdf`
- ConversionJob dibuat dengan status `Done` langsung (synchronous completion)
- Download via existing `GET /api/v1/convert/jobs/{id}/download` → `Content-Type: application/zip`

## Tech Stack

- **Rust 2024 edition** (sesuai `Cargo.toml`)
- **Axum 0.8** — multipart, routing, handler
- **lopdf 0.40** — split PDF (pure Rust, no new deps)
- **zip 2** — packed ZIP output (sudah dependency, dipakai `pdf-to-image`)
- **SQLx + PostgreSQL** — ConversionJob persistence
- **utoipa 5** — OpenAPI documentation
- **No new crate dependencies**

## Commands

```bash
Build:     cargo build
Check:     cargo check
Test:      cargo test -- --coverage
Lint:      cargo clippy -- -D warnings
Format:    cargo fmt
Run:       cargo run
```

## Range Format

```
ranges ::= segment ( "," segment )*
segment ::= page | page "-" page
page    ::= positive integer (1-based, no leading zeros required)
```

Aturan validasi:

- Minimal satu segment (empty/whitespace-only `ranges` → `400 RANGES_REQUIRED`)
- Setiap page ≥ 1
- Untuk `start-end`: `start ≤ end`
- Setiap page dalam semua range ≤ `PdfInfo.page_count`
- Maksimum 50 segment (mirror merge max file count)
- Segment malformed → `400 INVALID_RANGES`
- **Overlapping ranges dibolehkan** — halaman yang sama boleh muncul di beberapa output (independent copies)
- **Gaps dibolehkan** — halaman yang tidak tercakup range apa pun diabaikan (tidak wajib full coverage)

Contoh mapping (`"1-3,5,7-9"` pada PDF 10 halaman):

| Range segment | Output ZIP |
|---------------|------------|
| `1-3` | `part_001_pages_1-3.pdf` (3 halaman) |
| `5` | `part_002_page_5.pdf` (1 halaman) |
| `7-9` | `part_003_pages_7-9.pdf` (3 halaman) |

## Multipart Contract

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `file` | binary | Yes | Satu file PDF |
| `ranges` | text | Yes | Comma-separated 1-based inclusive page ranges, e.g. `"1-3,5,7-9"` |

```bash
curl -X POST /api/v1/tools/split-pdf \
  -H "Authorization: Bearer $TOKEN" \
  -F "file=@document.pdf" \
  -F "ranges=1-3,5,7-9"
```

## Sync Flow

```
POST /api/v1/tools/split-pdf
  → validasi extension .pdf
  → validasi PDF (PdfValidator)
  → parse & validasi ranges terhadap page_count
  → save uploads/{user_id}/{job_id}/input.pdf
  → split in-process (lopdf, spawn_blocking)
  → pack parts ke ZIP (zip crate)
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

## Project Structure

```
src/
├── domain/
│   ├── pdf_splitter.rs          ← NEW: PdfSplitter trait + PageRange + parse/validate helpers
│   ├── conversion_job.rs        ← MODIFY: add SplitPdf ke JobType (3 method)
│   └── activity_log.rs          ← MODIFY: add split_pdf() factory
├── infrastructure/
│   ├── lopdf_pdf_splitter.rs    ← NEW: LopdfPdfSplitter via delete_pages
│   ├── mod.rs                   ← MODIFY: export module
│   └── unoserver_client.rs      ← MODIFY: SplitPdf di from_job_type (defensive)
├── application/
│   ├── conversion.rs            ← MODIFY: SplitPdfResult, Converters.pdf_splitter, split_pdf(), create_split_zip, download content-type
│   └── conversion_worker.rs     ← MODIFY: sync guard untuk SplitPdf
├── presentation/
│   ├── dto/conversion.rs        ← MODIFY: SplitPdfRequest, SplitPdfResponse
│   ├── handlers/conversion.rs   ← MODIFY: upload_split_pdf, read_split_pdf_upload
│   ├── router.rs                ← MODIFY: route /api/v1/tools/split-pdf
│   └── openapi.rs               ← MODIFY: path + schema registration
├── lib.rs                       ← MODIFY: wire LopdfPdfSplitter ke Converters
└── domain/mod.rs                ← MODIFY: export pdf_splitter
tests/
├── support/fixtures.rs          ← MODIFY: multipart_split_pdf_body()
├── support/mocks.rs             ← MODIFY: MockPdfSplitter + wire di conversion_service()
├── support/app.rs               ← MODIFY: wire real LopdfPdfSplitter
├── conversion_use_cases.rs      ← MODIFY: unit test split_pdf
├── api_integration.rs           ← MODIFY: integration test endpoint
└── openapi_test.rs              ← MODIFY: expected path /api/v1/tools/split-pdf
```

## Code Style

Mengikuti pola `pdf_merger` / `pdf_text_extractor` (domain trait + sync `fn`), use case `compress_pdf` (async storage/DB), dan ZIP packing dari `ConversionWorker::create_zip`.

```rust
// domain/pdf_splitter.rs
type DynError = Box<dyn std::error::Error + Send + Sync>;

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
    fn split(&self, input: &[u8], ranges: &[PageRange]) -> Result<Vec<SplitPdfPart>, DynError>;
}

pub fn parse_page_ranges(spec: &str) -> Result<Vec<PageRange>, String>;
pub fn validate_ranges_against_page_count(ranges: &[PageRange], page_count: usize) -> Result<(), String>;
```

```rust
// infrastructure/lopdf_pdf_splitter.rs
impl PdfSplitter for LopdfPdfSplitter {
    fn split(&self, input: &[u8], ranges: &[PageRange]) -> Result<Vec<SplitPdfPart>, DynError> {
        // Per range: load_mem → delete_pages(pages Lain) → prune_objects → renumber_objects → save_to
    }
}
```

## Testing Strategy

- **Unit test** `src/domain/pdf_splitter.rs`: parser ranges (valid/invalid), validate terhadap page_count
- **Unit test** `src/infrastructure/lopdf_pdf_splitter.rs`: split `"1-2,4-5"` pada PDF 5 halaman → 2 part, masing-masing valid `%PDF`, validator lolos
- **Unit test** `tests/conversion_use_cases.rs`: `split_pdf` dengan `MockPdfSplitter` → `JobStatus::Done`, activity `split_pdf`, output `.zip`; non-PDF extension → `InvalidFile`; invalid ranges → `InvalidFile`
- **Integration test** `tests/api_integration.rs`: tanpa token → 401; valid PDF + `"1-2,3"` → 200, `part_count == 2`, download ZIP `Content-Type: application/zip` + magic `PK`; non-PDF → 400 `INVALID_FILE`; range melebihi page count → 400
- **OpenAPI test**: path `/api/v1/tools/split-pdf` terdaftar

## Boundaries

- **Always**: Validasi magic bytes (`%PDF`) + ukuran ≤ MAX_UPLOAD_SIZE_MB via `LopPdfValidator`
- **Always**: Reject encrypted PDF (validator)
- **Always**: Cap ranges ≤ 50
- **Always**: Gunakan `spawn_blocking` untuk operasi lopdf (CPU-bound)
- **In-process only** — tidak ada subprocess, tidak ada 503 path
- **Ask first**: Menambah crate dependency
- **Ask first**: Database migration (tidak diperlukan — `job_type` adalah `TEXT`)
- **Never**: Skip PDF validation

## Success Criteria

1. `POST /api/v1/tools/split-pdf` menerima multipart `file` + `ranges`
2. Return 200 dengan JSON: `{ job_id, page_count, part_count, input_size_bytes, zip_size_bytes, ranges, download_url }`
3. ZIP hasil split bisa didownload via existing `GET /api/v1/convert/jobs/{id}/download` (`Content-Type: application/zip`)
4. `cargo check` passes
5. `cargo clippy` clean
6. OpenAPI docs updated di `/scalar`
7. Tests konsisten dengan tools lain (compress/merge/extract)

## Open Questions

- None. Semua decision diambil dari `docs/explorer-findings-split-pdf.md` (1-based ranges, satu PDF per segment, overlap/gap dibolehkan, max 50 segments).
