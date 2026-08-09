# Explorer Findings: MVP3 PDF Tools Test Coverage Audit

> Research-only artifact. Audits test coverage for the four MVP3 synchronous PDF tool endpoints and lists exact gaps plus an implementation checklist for the test executor.
>
> **Date:** 2026-08-08 · **Scope:** compress-pdf, merge-pdf, pdf-extract-text, split-pdf

---

## 1. Tools Under Test

| # | Endpoint | Multipart fields | Handler helper |
|---|----------|------------------|----------------|
| 1 | `POST /api/v1/tools/compress-pdf` | `file` (PDF) + `level` (`low`\|`medium`\|`high`) | `read_compress_pdf_upload` |
| 2 | `POST /api/v1/tools/merge-pdf` | one or more `file` (PDF) + optional `order` (0-based CSV) | `read_uploaded_pdfs` |
| 3 | `POST /api/v1/tools/pdf-extract-text` | `file` (PDF) | `read_uploaded_file` |
| 4 | `POST /api/v1/tools/split-pdf` | `file` (PDF) + `ranges` (1-based CSV) | `read_split_pdf_upload` |

All four return **200 OK** synchronously with `download_url` pointing at `GET /api/v1/convert/jobs/{id}/download`.

---

## 2. Coverage Matrix

Legend: ✅ covered · ❌ missing · ⚠️ partial (covered elsewhere but not at this layer)

| Dimension | compress-pdf | merge-pdf | pdf-extract-text | split-pdf |
|-----------|:------------:|:---------:|:----------------:|:---------:|
| **A. Unit (lib / infra)** | ❌ | ✅ 3 tests | ✅ 4 tests | ✅ 6 tests |
| **B. Use-case (`conversion_use_cases.rs`)** | ❌ | ✅ 4 tests | ✅ 2 tests | ✅ 6 tests |
| **C. OpenAPI path registered** | ✅ | ✅ | ✅ | ✅ |
| **D. Integration auth (401)** | ❌ | ✅ | ✅ | ✅ |
| **E. Integration happy path + download** | ❌ | ✅ | ✅ | ✅ |
| **F. Integration validation errors** | ❌ | ⚠️ 2/3 | ⚠️ 1/2 | ⚠️ 2/3 |
| **G. Use-case download content-type** | ❌ | ❌ | ✅ | ✅ |

### 2.1 Existing tests (inventory)

#### compress-pdf — **no dedicated tests**

| Layer | Tests |
|-------|-------|
| Unit | None in `ghostscript_client.rs` or `domain/pdf_compressor.rs` |
| Use-case | None |
| OpenAPI | Path listed in `openapi_test.rs` |
| Integration | None |

Infrastructure exists: `MockPdfCompressor` in `tests/support/mocks.rs` is wired into `conversion_service()` but never exercised by a compress use-case test.

#### merge-pdf

| Layer | Test name | What it asserts |
|-------|-----------|-----------------|
| Unit | `merges_two_pdfs_into_one` | 3 pages merged, `%PDF` header |
| Unit | `empty_input_is_rejected` | Empty slice → err |
| Unit | `merged_output_passes_validator` | Output validates via `LopPdfValidator` |
| Use-case | `merge_pdf_creates_done_job_and_logs_activity` | Done job, stats, activity, multi-file storage |
| Use-case | `merge_pdf_rejects_empty_files` | `InvalidFile` |
| Use-case | `merge_pdf_rejects_order_length_mismatch` | `InvalidFile` |
| Use-case | `merge_pdf_rejects_non_pdf_extension` | `InvalidFile` |
| Integration | `merge_pdf_without_token_returns_401` | 401 |
| Integration | `merge_pdf_merges_two_pdfs_and_allows_download` | 200, JSON stats, download `application/pdf`, `%PDF` bytes |
| Integration | `merge_pdf_rejects_non_pdf_upload` | 400 `INVALID_FILE` |
| Integration | `merge_pdf_rejects_invalid_order` | 400 |

#### pdf-extract-text

| Layer | Test name | What it asserts |
|-------|-----------|-----------------|
| Unit | `extracts_text_from_single_page` | page count, text contains `page-0` |
| Unit | `extracts_text_from_multi_page_in_order` | 3 pages, ordered text |
| Unit | `empty_pdf_returns_empty_text` | 0 pages, empty string |
| Unit | `rejects_non_pdf_input` | err on plain text |
| Use-case | `extract_pdf_text_creates_done_job_and_logs_activity` | Done job, preview, activity |
| Use-case | `extract_pdf_text_rejects_non_pdf_extension` | `InvalidFile` |
| Use-case | `extract_pdf_text_download_uses_text_plain_content_type` | `text/plain; charset=utf-8`, `.txt`, mock text |
| Integration | `extract_pdf_text_without_token_returns_401` | 401 |
| Integration | `extract_pdf_text_extracts_text_and_allows_download` | 200, stats, preview, download text/plain, `page-0` |
| Integration | `extract_pdf_text_rejects_non_pdf_upload` | 400 `INVALID_FILE` |

#### split-pdf

| Layer | Test name | What it asserts |
|-------|-----------|-----------------|
| Unit | `splits_5_page_pdf_into_two_parts` | 2 parts, correct page counts |
| Unit | `identity_range_returns_full_document` | Single full-doc part |
| Unit | `each_part_passes_validator` | Each part validates |
| Unit | `empty_ranges_are_rejected` | err |
| Unit | `out_of_bounds_range_errors` | err without pre-validation |
| Unit | `validated_ranges_accepted` | domain range validation |
| Use-case | `split_pdf_creates_done_job_and_logs_activity` | Done job, stats, ranges, activity |
| Use-case | `split_pdf_rejects_non_pdf_extension` | `InvalidFile` |
| Use-case | `split_pdf_rejects_invalid_ranges` | `InvalidFile` (e.g. `3-1`) |
| Use-case | `split_pdf_rejects_range_exceeding_page_count` | `InvalidFile` |
| Use-case | `split_pdf_download_uses_zip_content_type` | `application/zip`, `.zip`, `PK` magic |
| Integration | `split_pdf_without_token_returns_401` | 401 |
| Integration | `split_pdf_splits_and_allows_zip_download` | 200, stats, download `application/zip`, `PK` |
| Integration | `split_pdf_rejects_non_pdf_upload` | 400 `INVALID_FILE` |
| Integration | `split_pdf_rejects_missing_ranges` | 400 `RANGES_REQUIRED` |

---

## 3. Exact Gaps

### 3.1 compress-pdf — **largest gap (entire test surface missing except OpenAPI path)**

| Gap | Detail |
|-----|--------|
| No use-case tests | `compress_pdf` in `src/application/conversion.rs` (lines 459–553) is untested |
| No integration tests | No auth, happy path, validation, or download coverage |
| No multipart fixture | `tests/support/fixtures.rs` has `multipart_split_pdf_body` (file + extra field) but **no** `multipart_compress_pdf_body` (file + `level`) |
| No unit tests | `GhostscriptPdfCompressor` and `CompressionLevel::parse_level` untested |
| Mock unused | `MockPdfCompressor` ready in mocks but no test calls `compress_pdf` |

Handler contract (`read_compress_pdf_upload`):

- Missing `file` → 400 `FILE_REQUIRED`
- Missing `level` → 400 `LEVEL_REQUIRED`
- Invalid `level` → 400 `INVALID_LEVEL`
- Non-PDF extension → 400 `INVALID_FILE` (via use-case)
- Ghostscript unavailable → 503 `COMPRESSION_UNAVAILABLE`

Download content-type for `JobType::CompressPdf` is `application/pdf` (see `download_converted_file` in `conversion.rs`).

### 3.2 merge-pdf — minor gaps

| Gap | Detail |
|-----|--------|
| No use-case download test | Integration covers `application/pdf` download; use-case layer lacks `merge_pdf_download_uses_pdf_content_type` (split/extract have this pattern) |
| No integration empty-files test | Use-case has `merge_pdf_rejects_empty_files`; integration does not POST zero files |
| No integration max-files test | Use-case enforces max 50 in application code; untested at HTTP layer |

### 3.3 pdf-extract-text — minor gaps

| Gap | Detail |
|-----|--------|
| No corrupt-PDF integration test | Use-case validates via `PdfValidator`; no HTTP test with `corrupt_pdf_bytes()` fixture (fixture exists in `fixtures.rs`) |
| No use-case corrupt-PDF test | Only extension check tested at use-case layer |

### 3.4 split-pdf — minor gaps

| Gap | Detail |
|-----|--------|
| No integration invalid-ranges test | Use-case covers `3-1` and page-count overflow; integration only tests missing `ranges` (`RANGES_REQUIRED`), not malformed/out-of-bounds specs |
| No integration range-exceeds-pages test | Covered in use-case only |

---

## 4. Recommended Tests to Add

### 4.1 compress-pdf (priority — fill entire missing surface)

#### Fixture (`tests/support/fixtures.rs`)

```rust
pub fn multipart_compress_pdf_body(filename: &str, pdf_bytes: &[u8], level: &str) -> (String, Vec<u8>)
```

Mirror `multipart_split_pdf_body`: boundary `----task-tools-test-boundary`, fields `file` then `level`.

#### Use-case tests (`tests/conversion_use_cases.rs`)

| Test name | Assertions |
|-----------|------------|
| `compress_pdf_creates_done_job_and_logs_activity` | 200-path via service; `JobType::CompressPdf`, `JobStatus::Done`, output `.pdf`, `original_size_bytes` / `compressed_size_bytes` / `compression_ratio`, activity action `compress_pdf`, download_url contains job_id, compressed bytes contain `%mock-compressed` |
| `compress_pdf_rejects_non_pdf_extension` | `InvalidFile` for `.txt` upload |
| `compress_pdf_download_uses_pdf_content_type` | `download_converted_file` → `application/pdf`, filename ends `.pdf`, bytes start `%PDF` |
| `compress_pdf_propagates_compression_unavailable` | Inject a mock compressor that returns `CompressError::Unavailable` → `ApplicationError::CompressionUnavailable` (requires small test-only mock or `conversion_service_with_compressor` helper) |

#### Integration tests (`tests/api_integration.rs`)

All follow DATABASE_URL skip pattern (§5). Happy-path tests additionally check Ghostscript availability (§6).

| Test name | Assertions |
|-----------|------------|
| `compress_pdf_without_token_returns_401` | 401, no auth header |
| `compress_pdf_compresses_and_allows_download` | 200, JSON `original_size_bytes`, `compressed_size_bytes`, `compression_ratio` ∈ (0,1] for real gs, download `application/pdf`, bytes start `%PDF` |
| `compress_pdf_rejects_non_pdf_upload` | 400 `INVALID_FILE` |
| `compress_pdf_rejects_missing_level` | 400 `LEVEL_REQUIRED` (file only, no level field) |
| `compress_pdf_rejects_invalid_level` | 400 `INVALID_LEVEL` (level=`ultra`) |
| `compress_pdf_rejects_missing_file` | 400 `FILE_REQUIRED` (level only, no file) |

Optional (if gs intentionally absent in some CI jobs):

| Test name | Assertions |
|-----------|------------|
| `compress_pdf_returns_503_when_ghostscript_unavailable` | Set `GS_BINARY_PATH=/nonexistent/gs` in isolated test OR document as manual/CI-with-gs-only |

### 4.2 merge-pdf (nice-to-have parity)

| Test name | Layer | Assertions |
|-----------|-------|------------|
| `merge_pdf_download_uses_pdf_content_type` | use-case | Same pattern as split/extract download tests |
| `merge_pdf_rejects_empty_files` | integration | 400 `INVALID_FILE`, authenticated POST with zero `file` parts |
| `merge_pdf_rejects_invalid_order` | use-case | Already in integration; optional duplicate at use-case if desired |

### 4.3 pdf-extract-text (nice-to-have)

| Test name | Layer | Assertions |
|-----------|-------|------------|
| `extract_pdf_text_rejects_corrupt_pdf` | integration | 400 `INVALID_FILE` using `corrupt_pdf_bytes()` |

### 4.4 split-pdf (nice-to-have)

| Test name | Layer | Assertions |
|-----------|-------|------------|
| `split_pdf_rejects_invalid_ranges` | integration | 400 `INVALID_FILE` for ranges=`3-1` on 1-page PDF |
| `split_pdf_rejects_range_exceeding_page_count` | integration | 400 for ranges=`2` on 1-page PDF |

### 4.5 Unit tests (optional, lower priority)

| Location | Test | Assertions |
|----------|------|------------|
| `domain/pdf_compressor.rs` `#[cfg(test)]` | `parse_level_accepts_valid_values` | low/medium/high (case-insensitive) |
| same | `parse_level_rejects_unknown` | err message mentions valid values |
| `ghostscript_client.rs` | defer to integration | Subprocess mocking is heavy; use-case mock + real-gs integration is sufficient for MVP |

---

## 5. DATABASE_URL Skip Pattern

All integration tests in `tests/api_integration.rs` gate on Postgres:

```rust
if std::env::var("DATABASE_URL").is_err() {
    eprintln!("skipping: DATABASE_URL not set");
    return;
}
```

This appears at the **top of every integration test function** (including all merge/split/extract MVP3 tests). Tests do not fail — they no-op when the env var is absent.

`setup_test_app()` in `tests/support/app.rs` additionally `expect`s `DATABASE_URL` and runs migrations, so the skip guard must precede the call.

**Rule for new compress integration tests:** copy the identical guard block from `merge_pdf_without_token_returns_401` or `split_pdf_without_token_returns_401`.

---

## 6. Ghostscript: Use-Case vs Integration

| Layer | Compressor | Rationale |
|-------|------------|-----------|
| **Use-case** (`conversion_use_cases.rs`) | `MockPdfCompressor` via `conversion_service()` | Already wired in `tests/support/mocks.rs` line 592. Deterministic, no external binary, fast. Assert mock marker `%mock-compressed` in output bytes. |
| **Integration** (`api_integration.rs` via `setup_test_app`) | Real `GhostscriptPdfCompressor` | `app.rs` lines 113–116 use `GS_BINARY_PATH` (default `gs`) and 60s timeout. Merge/split/extract use real lopdf — compress is the only MVP3 tool needing an external binary. |

### Recommended integration strategy for compress

1. **Auth + validation tests** (missing file, missing level, invalid level, non-PDF): run whenever `DATABASE_URL` is set — **do not require Ghostscript**. These fail at multipart parsing or PDF validation before gs is invoked.

2. **Happy-path + download test**: requires working `gs` on PATH (or `GS_BINARY_PATH`). Recommended guard:

```rust
fn ghostscript_available() -> bool {
    let bin = std::env::var("GS_BINARY_PATH").unwrap_or_else(|_| "gs".to_string());
    std::process::Command::new(&bin)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

// At top of happy-path test, after DATABASE_URL check:
if !ghostscript_available() {
    eprintln!("skipping: ghostscript not available");
    return;
}
```

3. **503 unavailable test**: optional; easiest at use-case layer with mock. At integration layer would need separate app setup with bad `GS_BINARY_PATH`.

4. **CI recommendation:** document that compress integration happy-path needs `ghostscript` package installed (same as production). Validation-only tests still add value without gs.

---

## 7. File Checklist for Executor

| # | File | Action |
|---|------|--------|
| 1 | `tests/support/fixtures.rs` | Add `multipart_compress_pdf_body(filename, pdf_bytes, level)` |
| 2 | `tests/conversion_use_cases.rs` | Add 3–4 `compress_pdf_*` tests (happy, non-pdf, download content-type, optional unavailable) |
| 3 | `tests/api_integration.rs` | Add 5–6 `compress_pdf_*` integration tests with DATABASE_URL skip |
| 4 | `tests/api_integration.rs` | Import `multipart_compress_pdf_body` in fixtures use list |
| 5 | `tests/support/mocks.rs` | Optional: add `conversion_service_with_compressor(...)` if testing 503 at use-case layer |
| 6 | `tests/conversion_use_cases.rs` | Optional: `merge_pdf_download_uses_pdf_content_type` |
| 7 | `tests/api_integration.rs` | Optional: `merge_pdf_rejects_empty_files`, split invalid-range integration tests |
| 8 | `src/domain/pdf_compressor.rs` | Optional: unit tests for `CompressionLevel::parse_level` |
| 9 | `docs/spec-compress-pdf.md` | Already lists integration test intent (§138) — no change required |

### Suggested implementation order

1. `multipart_compress_pdf_body` fixture
2. Use-case happy path + validation (unblocks without DB or gs)
3. Integration 401 + validation errors (needs DB only)
4. Integration happy path + download (needs DB + gs)
5. Parity tests for merge/split/extract gaps

### Verification commands

```bash
# Use-case only (no DATABASE_URL needed)
cargo test --test conversion_use_cases compress_pdf

# All use-case MVP3 tools
cargo test --test conversion_use_cases extract_pdf_text split_pdf merge_pdf compress_pdf

# Integration (requires DATABASE_URL; compress happy path also needs gs)
DATABASE_URL=postgres://... cargo test --test api_integration compress_pdf merge_pdf split_pdf extract_pdf_text

# OpenAPI (already passes)
cargo test --test openapi_test

# Lib unit tests (merge/split/extract; compress has none yet)
cargo test lopdf_pdf_merger lopdf_pdf_splitter lopdf_pdf_text_extractor
```

---

## 8. Summary

| Tool | Coverage status | Critical gap |
|------|-----------------|--------------|
| compress-pdf | **~10%** (OpenAPI only) | Entire use-case + integration + fixture surface |
| merge-pdf | **~90%** | Use-case download content-type; integration empty-files |
| pdf-extract-text | **~85%** | Corrupt PDF at integration layer |
| split-pdf | **~90%** | Invalid/out-of-bounds ranges at integration layer |

**Primary executor work:** implement compress-pdf tests following the established merge/split/extract patterns — `MockPdfCompressor` for use-cases, DATABASE_URL skip for integration, Ghostscript availability skip for compress happy-path only.
