# Spec: Compress PDF — MVP 3

## Objective

Implementasi endpoint `POST /api/v1/tools/compress-pdf` yang mengurangi ukuran file PDF menggunakan Ghostscript subprocess. Endpoint bersifat **synchronous** — upload, compress, save to storage, return download URL dalam satu request.

**User story**: Sebagai user, saya ingin meng-compress PDF saya dengan pilihan level kompresi (low/medium/high) dan mendapat info perbandingan ukuran before/after.

**Success criteria**:
- Endpoint menerima multipart upload PDF + field `level` (low|medium|high)
- Kompresi dijalankan sinkron via Ghostscript subprocess (stdin → stdout)
- Response berisi: job_id, original_size_bytes, compressed_size_bytes, compression_ratio, download_url
- File hasil tersimpan di storage: `outputs/{job_id}/output.pdf`
- File asli tersimpan di storage: `uploads/{user_id}/{job_id}/input.pdf`
- ConversionJob record dibuat dengan status `Done` langsung (synchronous completion)
- Ghostscript tidak tersedia → 503 Service Unavailable

## Tech Stack

- **Rust 2024 edition** (sesuai `Cargo.toml`)
- **Axum 0.8** — multipart, routing, handler
- **Ghostscript** (`gs` binary) — compression engine via subprocess
- **lopdf 0.40** — PDF validation (magic bytes, page count) — already in deps
- **SQLx + PostgreSQL** — ConversionJob persistence
- **utoipa 5** — OpenAPI documentation
- **No new crate dependencies** — Ghostscript via `tokio::process::Command`

## Commands

```bash
Build:     cargo build
Check:     cargo check
Test:      cargo test -- --coverage
Lint:      cargo clippy -- -D warnings
Format:    cargo fmt
Run:       cargo run
```

## Ghostscript Compression Levels

| Level | GS Setting | DPI | Use Case |
|-------|-----------|-----|----------|
| `low` | `-dPDFSETTINGS=/printer` | 300 | Minimal compression, kualitas tinggi |
| `medium` | `-dPDFSETTINGS=/ebook` | 150 | Balanced |
| `high` | `-dPDFSETTINGS=/screen` | 72 | Maximum compression, smallest file |

Command pattern (stdin → stdout, no temp files):
```bash
gs -sDEVICE=pdfwrite \
   -dCompatibilityLevel=1.4 \
   -dPDFSETTINGS=/ebook \
   -dNOPAUSE -dQUIET -dBATCH \
   -sOutputFile=- \
   -
```

## Project Structure

```
src/
├── domain/
│   ├── pdf_compressor.rs       ← NEW: trait + CompressionLevel enum
│   └── conversion_job.rs       ← MODIFY: add CompressPdf to JobType
├── infrastructure/
│   ├── ghostscript_client.rs   ← NEW: Ghostscript subprocess wrapper
│   └── conversion_job_repository.rs  ← no changes needed
├── application/
│   ├── conversion.rs           ← ADD: compress_pdf method to ConversionService
│   └── error.rs                ← MODIFY: add CompressionError variant
├── presentation/
│   ├── handlers/
│   │   └── conversion.rs       ← ADD: upload_compress_pdf handler
│   ├── dto/
│   │   └── conversion.rs       ← ADD: CompressPdfResponse DTO
│   ├── router.rs               ← ADD: /api/v1/tools/compress-pdf route
│   └── openapi.rs              ← ADD: path + schema registration
├── lib.rs                      ← MODIFY: wire GhostscriptPdfCompressor into DI
└── config/env.rs               ← ADD: gs binary path config (optional, default "gs")
```

## Code Style

Mengikuti pola yang sudah ada di codebase. Contoh: `UnoserverClient` pattern untuk subprocess:

```rust
// Domain trait — domain/pdf_compressor.rs
type DynError = Box<dyn std::error::Error + Send + Sync>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum CompressionLevel {
    Low,
    Medium,
    High,
}

impl CompressionLevel {
    pub fn gs_setting(&self) -> &str {
        match self {
            Self::Low => "/printer",
            Self::Medium => "/ebook",
            Self::High => "/screen",
        }
    }
}

pub trait PdfCompressor: Send + Sync {
    async fn compress(&self, input: &[u8], level: CompressionLevel) -> Result<Vec<u8>, DynError>;
}
```

```rust
// Infrastructure — ghostscript_client.rs
pub struct GhostscriptPdfCompressor {
    gs_binary: String,
    timeout_secs: u64,
}
// Pattern: tokio::process::Command, stdin/stdout, kill_on_drop(true), timeout
// Identik dengan UnoserverClient pattern
```

```rust
// Application — compress_pdf method
pub async fn compress_pdf(
    &self,
    user_id: Uuid,
    file_bytes: &[u8],
    original_filename: &str,
    level: CompressionLevel,
) -> Result<CompressPdfResult, ApplicationError>
// Flow: validate → save input → compress → save output → create job(Done) → log activity → return
```

## Testing Strategy

- **Unit test** (`tests/`): GhostscriptPdfCompressor dengan real `gs` binary (skip if not installed)
- **Unit test**: CompressionLevel enum → gs_setting mapping
- **Integration test**: `POST /api/v1/tools/compress-pdf` — upload valid PDF → expect 200 + compressed file
- **Integration test**: Auth guard (no token → 401)
- **Integration test**: Invalid file (non-PDF → 400)
- **Integration test**: Ghostscript unavailable → 503

## Boundaries

- **Always**: Validate magic bytes (`%PDF`) before processing, validate file size ≤ MAX_UPLOAD_SIZE_MB
- **Always**: Use `kill_on_drop(true)` on Ghostscript subprocess
- **Always**: Apply timeout to subprocess call
- **Ask first**: Adding new crate dependencies (should be none)
- **Ask first**: Database migration changes
- **Never**: Write temp files to disk — use stdin/stdout pipes only
- **Never**: Skip PDF validation

## Success Criteria

1. `POST /api/v1/tools/compress-pdf` accepts multipart with `file` + `level` fields
2. Returns 200 with JSON: `{ job_id, original_size_bytes, compressed_size_bytes, compression_ratio, download_url }`
3. Compressed PDF downloadable via existing `GET /api/v1/convert/jobs/{id}/download`
4. Works with all 3 compression levels
5. `cargo check` passes
6. `cargo clippy` clean
7. OpenAPI docs updated at `/scalar`

## Open Questions

- None at this time. All resolved via user input.
