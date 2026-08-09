# Spec: Merge PDF — MVP 3

## Objective

Implementasi endpoint `POST /api/v1/tools/merge-pdf` yang menggabungkan beberapa file PDF menjadi satu file PDF. Endpoint bersifat **synchronous** — upload, merge, save to storage, return download URL dalam satu request.

**User story**: Sebagai user, saya ingin menggabungkan beberapa PDF dengan urutan yang bisa saya tentukan dan mendapat satu file PDF hasil gabungan yang bisa langsung di-download.

**Success criteria**:
- Endpoint menerima multipart upload satu atau lebih field `file` (PDF) + field `order` opsional (indeks 0-based, comma-separated, mirror image-to-pdf)
- Setiap file divalidasi (magic bytes `%PDF`, ukuran ≤ `MAX_UPLOAD_SIZE_MB`, tidak terenkripsi, tidak korup)
- Merge dijalankan sinkron via `lopdf` (pure Rust, no new deps)
- Response berisi: job_id, file_count, total_pages, input_size_bytes, merged_size_bytes, download_url
- File hasil tersimpan di storage: `outputs/{job_id}/output.pdf`
- File asli tersimpan di storage: `uploads/{user_id}/{job_id}/pdfs/input_{seq:03}.pdf`
- ConversionJob record dibuat dengan status `Done` langsung (synchronous completion)
- Download via existing `GET /api/v1/convert/jobs/{id}/download`

## Tech Stack

- **Rust 2024 edition** (sesuai `Cargo.toml`)
- **Axum 0.8** — multipart, routing, handler
- **lopdf 0.40** — PDF merge engine (pure Rust, official `examples/merge.rs` pattern: object renumbering)
- **SQLx + PostgreSQL** — ConversionJob persistence
- **utoipa 5** — OpenAPI documentation
- **No new crate dependencies**

## Multipart Contract

| Field | Type | Required | Description |
|-------|------|----------|-------------|
| `file` | binary (repeatable) | Yes (≥1) | PDF files to merge |
| `order` | text | No | Comma-separated **0-based indices** ke urutan upload, misal `"2,0,1"` (mirror image-to-pdf) |

Contoh `curl`:

```bash
curl -X POST /api/v1/tools/merge-pdf \
  -H "Authorization: Bearer $TOKEN" \
  -F "file=@a.pdf" \
  -F "file=@b.pdf" \
  -F "file=@c.pdf" \
  -F "order=2,0,1"
```

Validasi (mirror `upload_image_to_pdf`):
- Minimal 1 file, maksimal 50 file
- Setiap file: ekstensi `.pdf` + `PdfValidator` (magic bytes, ukuran, tidak terenkripsi)
- Jika `order` ada: `order.len() == files.len()`, semua indeks valid (dalam range, unique)
- Default order: `0..files.len()` (urutan upload)

## Commands

```bash
Build:     cargo build
Check:     cargo check
Test:      cargo test
Lint:      cargo clippy -- -D warnings
Format:    cargo fmt
Run:       cargo run
```

## Project Structure

```
src/
├── domain/
│   ├── pdf_merger.rs            ← NEW: trait PdfMerger
│   ├── conversion_job.rs        ← MODIFY: add MergePdf ke JobType (+ output_extension, is_valid_input, default_input_extension)
│   ├── storage.rs               ← MODIFY: add pdf_dir_relative_path, save_pdf_input
│   ├── activity_log.rs          ← MODIFY: add merge_pdf() factory
│   └── mod.rs                   ← MODIFY: export pdf_merger
├── infrastructure/
│   ├── lopdf_pdf_merger.rs      ← NEW: LopdfPdfMerger (lopdf examples/merge.rs pattern)
│   ├── local_storage_repository.rs ← MODIFY: impl save_pdf_input / pdf_dir_relative_path
│   ├── unoserver_client.rs      ← MODIFY: MergePdf → ConvertFormat::Pdf (defensive)
│   └── mod.rs                   ← MODIFY: export lopdf_pdf_merger
├── application/
│   ├── conversion.rs            ← MODIFY: MergePdfResult, Converters.pdf_merger, merge_pdf()
│   ├── conversion_worker.rs     ← MODIFY: sync guard untuk MergePdf
│   └── error.rs                 ← no new variant (pakai InvalidFile / Unexpected)
├── presentation/
│   ├── handlers/conversion.rs   ← MODIFY: upload_merge_pdf + read_uploaded_pdfs
│   ├── dto/conversion.rs        ← MODIFY: MergePdfRequest, MergePdfResponse
│   ├── router.rs                ← MODIFY: route /api/v1/tools/merge-pdf
│   └── openapi.rs               ← MODIFY: path + schema registration
├── lib.rs                       ← MODIFY: wire LopdfPdfMerger ke Converters
tests/
├── support/mocks.rs             ← MODIFY: MockPdfMerger + wiring di conversion_service()
├── support/fixtures.rs          ← MODIFY: multipart_merge_pdf_body()
├── support/app.rs               ← MODIFY: wire LopdfPdfMerger di TestApp
├── conversion_use_cases.rs      ← MODIFY: unit test merge_pdf
├── api_integration.rs           ← MODIFY: integration tests
└── openapi_test.rs              ← MODIFY: expected paths
```

## Code Style

Mengikuti pola yang sudah ada di codebase.

```rust
// Domain trait — domain/pdf_merger.rs
type DynError = Box<dyn std::error::Error + Send + Sync>;

pub trait PdfMerger: Send + Sync {
    fn merge(&self, inputs: &[&[u8]]) -> Result<Vec<u8>, DynError>;
}
```

```rust
// Application — merge_pdf use case (mirror compress_pdf + upload_image_to_pdf)
pub async fn merge_pdf(
    &self,
    user_id: Uuid,
    files: &[(Vec<u8>, String)],   // (bytes, original_filename)
    order: Option<&[usize]>,
) -> Result<MergePdfResult, ApplicationError>
// Flow: validate all → save inputs → merge (spawn_blocking) → save output → create job(Done) → log activity → return
```

```rust
// Presentation — handler
pub async fn upload_merge_pdf(
    auth: AuthUser,
    State(state): State<AppState>,
    mut multipart: Multipart,
) -> Result<impl IntoResponse, AppError>
// 200 OK + ApiResponse<MergePdfResponse>
```

## Testing Strategy

- **Unit test** (`tests/conversion_use_cases.rs`): `merge_pdf` dengan mock — job `Done`, activity log `merge_pdf`, order length mismatch → `InvalidFile`, empty files → `InvalidFile`, max files exceeded → `InvalidFile`
- **Unit test** (`src/infrastructure/lopdf_pdf_merger.rs` atau test module): `LopdfPdfMerger` merge 2 PDF (output halaman = jumlah total), empty input → error
- **Integration test** (`tests/api_integration.rs`): tanpa token → 401; 2 PDF valid → 200 + `file_count == 2` + `download_url`; download merged file → 200 + `application/pdf` + header `%PDF`; upload non-PDF → 400; invalid order → 400
- **OpenAPI test** (`tests/openapi_test.rs`): `/api/v1/tools/merge-pdf` terdaftar

## Boundaries

- **Always**: Validate magic bytes (`%PDF`) + PdfValidator (tidak terenkripsi) per file sebelum merge
- **Always**: Validasi `order` (panjang == jumlah file, indeks valid & unique)
- **Always**: Batasi jumlah file (maks 50) dan ukuran per file (≤ MAX_UPLOAD_SIZE_MB)
- **Always**: Jalankan merge di `tokio::task::spawn_blocking` (CPU-bound, jangan block tokio worker)
- **Ask first**: Menambah dependency crate baru (harusnya none — pakai lopdf)
- **Ask first**: Perubahan database migration (harusnya none — `job_type` TEXT di PostgreSQL)
- **Never**: Lewati validasi PDF
- **Never**: Simpan bookmark/outline — MVP best-effort page append (lopdf example strips outlines)

## Success Criteria

1. `POST /api/v1/tools/merge-pdf` menerima multipart `file` (repeatable) + `order` opsional
2. Returns 200 dengan JSON: `{ job_id, file_count, total_pages, input_size_bytes, merged_size_bytes, download_url }`
3. Merged PDF bisa di-download via existing `GET /api/v1/convert/jobs/{id}/download` (Content-Type `application/pdf`)
4. Job record berstatus `done` langsung
5. `cargo check` passes
6. `cargo test` untuk area touched passes
7. OpenAPI docs updated di `/scalar`
8. Tanpa token → 401 (auth middleware sama dengan tools lain)

## Open Questions

- **Minimum file count**: 1 file di-allow (identity merge) — konsisten dengan image-to-pdf yang mengizinkan 1 image.
- **Page order**: halaman di-append per file sesuai urutan file (order). Reorder per-halaman bukan scope MVP (mirror image-to-pdf yang reorder per-file).
