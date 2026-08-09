# 📋 Task Tracker — Task Tools API

> **Project**: File Conversion & Processing API (PDF ↔ Word, Image ↔ PDF, Compress, Merge, dll.)
> **Stack**: Rust · Axum · PostgreSQL · SQLx · JWT
> **Last Updated**: 2026-08-08

---

## 🏗️ Project Roadmap Overview

```
✅ Auth Group      → ✅ MVP 1 (PDF→Word) → ✅ MVP 2 (More Conversions)
                  → 🔨 MVP 3 (Advanced Tools — Compress PDF ✅) → MVP 4 (Polish & Scale)
```

---

## ✅ Auth Group — SELESAI

> Semua fitur autentikasi dasar sudah selesai diimplementasi.

- **Register** — Endpoint registrasi user baru dengan validasi input & hashing password (Argon2)
- **Login** — Endpoint login dengan JWT access token + refresh token
- **Logout** — Invalidasi refresh token dari database
- **Rate Limiting** — Proteksi endpoint auth dari brute-force (tower_governor)
- **Login Attempt Tracking** — Pencatatan percobaan login (berhasil/gagal) di DB
- **Middleware Auth Guard** — Middleware validasi JWT untuk route yang dilindungi
- **OpenAPI / Scalar Docs** — Dokumentasi API interaktif via utoipa + utoipa-scalar
- **Database Migrations** — Setup migrasi PostgreSQL via SQLx

---

## 🚀 MVP 1 — PDF to Word Conversion

> **Goal**: Implementasi fitur konversi PDF → Word (`.docx`) dengan performa terbaik,
> dilengkapi activity logs, draft system, dan test coverage yang solid.
>
> **Engine**: LibreOffice Headless via `unoserver` (daemon mode) + Async Job Queue

### 📦 1.1 — Setup & Dependencies

- **unoserver — Podman Container (local dev)** ✅ SELESAI
  - Image custom dibuild: `localhost/task-tools-unoserver:latest`
  - Dockerfile: `docker/unoserver/Dockerfile` (Debian bookworm + LibreOffice 7.4 + unoserver 3.6)
  - Jalankan container: `podman run -d --name task-tools-unoserver -p 2003:2003 task-tools-unoserver:latest`
  - Bisa dikelola via **Podman Desktop**
- **unoconvert — client di host** ✅ SELESAI
  - Install via pipx: `pipx install unoserver` → binary `unoconvert` tersedia di PATH
  - Berkomunikasi ke container via TCP port `2003`
  - Mode **stdin/stdout** (file tidak perlu di-mount ke container):
    ```bash
    cat input.pdf | unoconvert \
      --host 127.0.0.1 --port 2003 \
      --convert-to docx \
      --input-filter "writer_pdf_import" \
      - - > output.docx
    ```
- **Konfigurasi `.env` untuk unoserver** ✅ SELESAI
  - Tambah variabel:
    ```env
    UNOSERVER_HOST=127.0.0.1
    UNOSERVER_PORT=2003
    UNOSERVER_TIMEOUT_SECS=60
    ```
  - Strategi fallback: jika unoserver tidak tersedia → return error `503 Service Unavailable`
- **Tambah crate `lopdf`** ke `Cargo.toml` ✅ SELESAI
  - Digunakan untuk operasi non-konversi: deteksi kompleksitas PDF, validasi magic bytes
  - Bukan sebagai engine konversi utama
- **Setup storage lokal** ✅ SELESAI
  - Buat abstraksi `StorageRepository` trait
  - Implementasi `LocalStorageRepository` untuk dev
  - Struktur folder: `uploads/{user_id}/{job_id}/input.pdf` & `outputs/{job_id}/output.docx`
  - Tambah config di `.env`: `STORAGE_BASE_PATH`, `MAX_UPLOAD_SIZE_MB`, `FILE_TTL_HOURS`
- **Database migration — file jobs** ✅ SELESAI
  - Buat tabel `conversion_jobs`:
    ```sql
    id UUID PK, user_id UUID FK, job_type VARCHAR,
    status VARCHAR (draft|queued|processing|done|failed),
    input_path TEXT, output_path TEXT,
    file_size_bytes BIGINT, duration_ms INT,
    error_message TEXT, created_at TIMESTAMPTZ, updated_at TIMESTAMPTZ
    ```
  - Buat tabel `activity_logs`:
    ```sql
    id UUID PK, user_id UUID FK, action VARCHAR,
    resource_type VARCHAR, resource_id UUID,
    ip_address VARCHAR, user_agent TEXT,
    metadata JSONB, created_at TIMESTAMPTZ
    ```

---

### 📂 1.2 — Domain Layer

- **Entity `ConversionJob`** ✅ SELESAI
  - Buat struct di `src/domain/conversion_job.rs`
  - Fields: `id`, `user_id`, `job_type` (enum: PdfToWord, WordToPdf, dll.), `status` (enum: Draft, Processing, Done, Failed), `input_file`, `output_file`, `created_at`, `updated_at`
- **Entity `ActivityLog`** ✅ SELESAI
  - Buat struct di `src/domain/activity_log.rs`
  - Fields: `id`, `user_id`, `action` (string), `resource_type`, `resource_id`, `ip_address`, `user_agent`, `created_at`
- **Repository Trait `ConversionJobRepository`** ✅ SELESAI
  - `create_job()` — simpan job baru sebagai Draft
  - `find_by_id()` — ambil job by ID
  - `find_by_user()` — list semua job milik user (dengan pagination)
  - `update_status()` — update status job (Processing → Done / Failed)
  - `delete_draft()` — hapus job yang masih Draft
- **Repository Trait `ActivityLogRepository`** ✅ SELESAI
  - `log_activity()` — insert log baru
  - `find_by_user()` — ambil history activity user (dengan pagination & filter)

---

### ⚙️ 1.3 — Application Layer (Use Cases)

- **Use Case: `UploadAndConvertPdfToWord`** ✅ SELESAI
  - Validasi file: magic bytes check (`%PDF`), hanya `.pdf`, ukuran max 50MB
  - Simpan file ke storage dengan nama sanitized (`{job_id}_input.pdf`)
  - Buat `ConversionJob` dengan status `**draft**`
  - Catat ke `activity_logs` (action: `upload_pdf`)
  - Return `job_id` + status `draft` → **202 Accepted** (tidak tunggu konversi selesai)
- **Use Case: `EnqueueConversionJob`** *(dipanggil saat user confirm draft)*  ✅ SELESAI
  - Update status job: `draft` → `queued`
  - Spawn Tokio async task untuk proses konversi di background:
    ```
    queued → processing → done / failed
    ```
  - Di dalam task: panggil `UnoserverClient::convert()`, ukur durasi, update DB
  - Jika gagal: simpan `error_message`, update status ke `failed`
- **Use Case: `GetConversionJobStatus`** ✅ SELESAI
  - Ambil status job by ID
  - Validasi ownership (user hanya bisa lihat job milik sendiri)
- **Use Case: `ListMyConversionJobs`**  ✅ SELESAI
  - Ambil semua job milik user yang login
  - Support pagination (`page`, `per_page`)
  - Filter by status (Draft, Done, Failed)
- **Use Case: `DeleteDraftJob`** ✅ SELESAI
  - Hapus job yang masih berstatus Draft
  - Hapus file upload dari storage
  - Validasi ownership
- **Use Case: `DownloadConvertedFile`** ✅ SELESAI
  - Validasi job sudah berstatus `Done`
  - Validasi ownership
  - Return file stream / presigned URL
  - Catat ke `activity_logs`

---

### 🗄️ 1.4 — Infrastructure Layer

- `**PgConversionJobRepository**` — implementasi SQLx query untuk semua method repository ✅ SELESAI
  - `create_job()`, `find_by_id()`, `find_by_user()` (pagination + filter status), `update_status()`, `delete_draft()`
- `**PgActivityLogRepository**` — implementasi SQLx query untuk activity log ✅ SELESAI
  - `log_activity()`, `find_by_user()` (pagination + filter action)
- `**UnoserverClient**` — wrapper `tokio::process` untuk `unoconvert` CLI binary ✅ SELESAI
  - Enum `ConvertFormat` (`Docx`, `Pdf`) dengan method `as_str()`, `input_filter()`, `from_job_type()`
  - Enum `ConvertError` dengan variant: `Spawn`, `MissingStdin`, `WriteStdin`, `Wait`, `Timeout`, `ProcessFailed`
  - Method publik: `async fn convert(input_bytes: Bytes, format: ConvertFormat) -> Result<Bytes, ConvertError>`
  - Kirim file via **stdin**, terima hasil via **stdout** — tidak perlu mount file ke container:
    ```rust
    let mut child = Command::new("unoconvert")
        .args(["--host", &host, "--port", &port, "--convert-to", format.as_str()])
        // --input-filter hanya dikirim jika relevan (misal: writer_pdf_import untuk PDF→DOCX)
        .args(["-", "-"])          // stdin → stdout
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .spawn()?;
    child.stdin.take()?.write_all(&input_bytes).await?;
    let output = child.wait_with_output().await?;
    ```
  - `**--input-filter**` dikirim otomatis berdasarkan format (PDF→DOCX: `writer_pdf_import`)
  - **Timeout**: `tokio::time::timeout(Duration::from_secs(timeout_secs), ...)` → error `ConvertError::Timeout`
  - **Retry**: 1x retry otomatis jika konversi pertama gagal, dengan log warning
  - `**kill_on_drop(true)`**: child process otomatis di-kill jika future di-drop (misal timeout)
  - Implementasi trait `UnoConverter`: baca dari disk → convert → tulis ke disk
- `**LopPdfValidator`** — validasi file sebelum konversi ✅ SELESAI
  - Cek magic bytes: pastikan header `%PDF` (bukan hanya ekstensi)
  - Cek ukuran ≤ `MAX_UPLOAD_SIZE_MB`
  - Hitung jumlah halaman & deteksi enkripsi via `lopdf`
- `**ConversionWorker`** *(inline di Application Layer)* — Tokio async background worker ✅ SELESAI
  - Spawn task saat `EnqueueConversionJob` dipanggil via `tokio::spawn`
  - Flow: `queued → processing → done / failed`
  - Update status & `duration_ms` di DB setelah selesai
  - Error di-log, status di-update ke `Failed` + simpan `error_message`

---

### 🌐 1.5 — Presentation Layer (Handlers & Routes)

- **DTO:** `UploadFileRequest` — multipart form (file) ✅ SELESAI
- **DTO:** `ConversionJobResponse` — response job detail (id, status, download_url, created_at) ✅ SELESAI
- **DTO:** `ListJobsResponse` — paginated list of jobs ✅ SELESAI
- **Handler: `POST /api/v1/convert/pdf-to-word`** ✅ SELESAI
  - Terima upload multipart
  - Panggil use case `UploadAndConvertPdfToWord`
  - Return `ConversionJobResponse`
- **Handler: `GET /api/v1/convert/jobs`** ✅ SELESAI
  - List semua job milik user yang login
  - Query params: `page`, `per_page`, `status`
- **Handler: `GET /api/v1/convert/jobs/:id`** ✅ SELESAI
  - Ambil detail & status satu job
- **Handler: `GET /api/v1/convert/jobs/:id/download`** ✅ SELESAI
  - Download file hasil konversi
- **Handler: `DELETE /api/v1/convert/jobs/:id`** ✅ SELESAI
  - Hapus job (hanya jika Draft)
- **Daftarkan routes ke router** dengan auth guard middleware ✅ SELESAI

---

### 📊 1.6 — Activity Logs Endpoint ✅ SELESAI

- **Handler: `GET /api/v1/me/activity-logs`**
  - Ambil history aktivitas user yang sedang login
  - Query params: `page`, `per_page`, `action` (filter)
  - Return paginated activity log

---

### 📝 1.7 — Draft System ✅ SELESAI

- **Flow Draft**: Upload file → simpan sebagai `Draft` → user konfirmasi → mulai konversi
  - Ini memungkinkan user membatalkan sebelum proses dimulai
  - Draft yang tidak dikonfirmasi bisa di-cleanup otomatis (via scheduled task / cron)
- **Handler: `POST /api/v1/convert/jobs/:id/confirm`**
  - Ubah status Draft → Processing, mulai konversi
  - (Alternatif: langsung proses tanpa confirm — pilih sesuai kebutuhan)

---

### 🧪 1.8 — Testing ✅ SELESAI

- **Unit Test: `PdfConverterService`**
  - Test konversi file PDF valid → DOCX
  - Test handling file rusak / bukan PDF
  - Test timeout handling
- **Unit Test: Use Cases**
  - Test `UploadAndConvertPdfToWord` dengan mock repository
  - Test `GetConversionJobStatus` — ownership check
  - Test `DeleteDraftJob` — hanya bisa hapus Draft
- **Integration Test: Endpoints**
  - `POST /convert/pdf-to-word` — upload valid → expect job created
  - `GET /convert/jobs` — list jobs milik user
  - `GET /convert/jobs/:id/download` — download file done
  - Test auth guard: tanpa token → 401
- **Performance Test**
  - Ukur waktu konversi untuk berbagai ukuran file (1MB, 10MB, 50MB)
  - Catat benchmark di `docs/benchmarks.md`
- **Update OpenAPI docs** untuk semua endpoint baru

---

### 📄 1.9 — Dokumentasi & Finalisasi MVP 1 ✅ SELESAI

- Update `README.md` dengan cara setup & run ✅
- Buat `docs/api-guide.md` — panduan penggunaan API konversi ✅
- Review error handling — pastikan semua error return format yang konsisten ✅
- Code review & refactor jika perlu ✅

---

## 🔜 MVP 2 — Tambah Format Konversi

> **Goal**: Perluas kemampuan konversi dengan format-format populer lainnya.

- **Word → PDF** (`POST /api/v1/convert/word-to-pdf`) ✅ SELESAI
  - Upload `.doc` / `.docx`, hasilkan `.pdf`
- **Image → PDF** (`POST /api/v1/convert/image-to-pdf`)  ✅ SELESAI
  - Upload satu atau banyak gambar (`.jpg`, `.jpeg`, `.png`)
  - Hasilkan satu file `.pdf`
  - Support pengaturan urutan halaman
- **PDF → Image** (`POST /api/v1/convert/pdf-to-image`)  ✅ SELESAI
  - Ekstrak setiap halaman PDF menjadi file gambar (`.png` / `.jpg`)
  - Return sebagai ZIP atau individual files
- **Extend `ConversionJob.job_type`** — tambah varian enum baru ✅ SELESAI
- **Unit & integration test** untuk setiap format baru ✅ SELESAI
- **Update OpenAPI docs** ✅ SELESAI

---

## 🔨 MVP 3 — PDF Tools ✅ SELESAI

> **Goal**: Fitur manipulasi PDF yang sering dibutuhkan.

- **Compress PDF** (`POST /api/v1/tools/compress-pdf`) ✅ SELESAI
  - Kurangi ukuran file PDF
  - Pilihan level kompresi (low, medium, high)
  - Return info: ukuran sebelum vs sesudah
  - Engine: Ghostscript subprocess (stdin → stdout, no temp files)
  - Level mapping: low → `/printer` (300 DPI), medium → `/ebook` (150 DPI), high → `/screen` (72 DPI)
  - Synchronous: upload → compress → save → return dalam satu request
  - Download via existing `GET /api/v1/convert/jobs/{id}/download`
  - Config: `GS_BINARY_PATH` (default: `gs`), `GS_TIMEOUT_SECS` (default: `60`)
  - Orchestration: Coordinator GLM-5.2 + Explorer Cursor Composer 2.5 Fast + Executor OMP/Grok-4.5
- **Merge PDF** (`POST /api/v1/tools/merge-pdf`) ✅ SELESAI
  - Upload beberapa file PDF (multipart field `file` berulang)
  - Optional field `order` (indeks 0-based, comma-separated) untuk urutan file
  - Hasilkan satu PDF gabungan via `lopdf` (pure Rust, no new deps)
  - Synchronous: validate → save inputs → merge → job `Done` → download_url
  - Response: job_id, file_count, total_pages, input_size_bytes, merged_size_bytes, download_url
  - Storage: `uploads/{user_id}/{job_id}/pdfs/input_{seq:03}.pdf` + `outputs/{job_id}/output.pdf`
  - Spec: `docs/spec-merge-pdf.md` · Findings: `docs/explorer-findings-merge-pdf.md`
  - Orchestration: Coordinator OMP/Grok + Explorer Cursor Composer 2.5 Fast + Executor Droid custom:9Router-0 (clinepass/deepseek-v4-flash High, skill:spec-driven-development)
- **Split PDF** (`POST /api/v1/tools/split-pdf`) ✅ SELESAI
  - Pisah PDF berdasarkan range halaman (`ranges` comma-separated 1-based inclusive)
  - Return ZIP berisi file-file hasil split (satu PDF per range segment)
  - Engine: `lopdf` pure Rust (`delete_pages` + `prune_objects` + `renumber_objects`)
  - Synchronous: validate → save input → split → pack ZIP → job `Done` → download_url
  - Response: job_id, page_count, part_count, input_size_bytes, zip_size_bytes, ranges, download_url
  - Storage: `uploads/{user_id}/{job_id}/input.pdf` + `outputs/{job_id}/output.zip`
  - Download via existing `GET /api/v1/convert/jobs/{id}/download` → `application/zip`
  - Spec: `docs/spec-split-pdf.md` · Findings: `docs/explorer-findings-split-pdf.md`
- **PDF → Text Extract** (`POST /api/v1/tools/pdf-extract-text`) ✅ SELESAI
  - Ekstrak teks mentah dari PDF
  - Berguna untuk indexing / OCR pipeline
  - Engine: `lopdf` pure Rust (`Document::extract_text`)
  - Synchronous: validate → save input → extract → save `.txt` → job `Done` → download_url
  - Response: job_id, page_count, char_count, byte_count, download_url, text_preview (opsional, cap 4096)
  - Storage: `uploads/{user_id}/{job_id}/input.pdf` + `outputs/{job_id}/output.txt`
  - Download via existing `GET /api/v1/convert/jobs/{id}/download` → `text/plain`
  - Spec: `docs/spec-pdf-extract-text.md` · Findings: `docs/explorer-findings-pdf-extract-text.md`
  - Orchestration: Coordinator OMP/Grok + Explorer Cursor Composer 2.5 Fast + Executor Droid custom:9Router-0 (deepseek-v4-flash Max, skill:spec-driven-development)
- **Unit & integration test** ✅ SELESAI — Compress + Merge + Extract + Split covered. Library unit tests: 50 pass. Use-case (`conversion_use_cases`): 28 pass (incl. compress happy/non-pdf/download/503 + merge download). Integration (`api_integration`): 28 pass (incl. compress 401/happy+download/400s, split invalid ranges, merge empty files, extract corrupt PDF; DB-dependent tests skip without `DATABASE_URL`, compress happy-path skips without Ghostscript). OpenAPI: 2 pass (4 MVP3 tool paths registered).
- **Update OpenAPI docs** ✅ SELESAI — endpoint + DTOs terdaftar di `/scalar`

---

## 🔜 MVP 4 — Polish, Optimasi & Scale

> **Goal**: Siapkan untuk production — performa, keamanan, dan UX developer.

- **Async Job Queue + SSE Status Update** ✅ SELESAI
  - Semua 12 `JobType` disatukan ke lifecycle seragam `Draft → Queued → Processing → Done/Failed`
  - Worker background `JobQueueWorker` mempoll `conversion_jobs` via PostgreSQL `FOR UPDATE SKIP LOCKED` (persisten saat restart)
  - Stale-job reclamation (startup + periodik 60s, threshold 120s) — reset job `processing` yang stuck kembali ke `queued`
  - SSE endpoint `GET /api/v1/convert/jobs/{id}/events` — replay status terakhir dari DB lalu forward event real-time via `tokio::sync::broadcast` keyed by job_id
  - Kolom `conversion_jobs.metadata JSONB` untuk parameter job (compress level, merge order, split ranges)
  - **Breaking change**: 4 endpoint tools (`compress-pdf`, `merge-pdf`, `pdf-extract-text`, `split-pdf`) berubah dari `200` inline-result menjadi `202 { job_id, status: draft }` + confirm + SSE — lihat `docs/api-guide.md`
  - Config baru: `WORKER_POLL_INTERVAL_MS` (1000), `WORKER_STALE_JOB_THRESHOLD_SECS` (120), `WORKER_CONCURRENCY` (1)
  - Deps baru (disetujui ADR-0003): `futures-util`, `tokio-stream`, `async-stream`
  - Spec: `docs/spec-async-job-queue.md` · Findings: `docs/explorer-findings-async-job-queue.md` · ADR: `docs/adr/0003-job-queue-and-sse-status-update.md`
- **File Cleanup** ✅ SELESAI
  - Scheduled job hapus file lama (> 24 jam setelah download) & Draft stale (> 1 jam)
  - `FileCleanupTask` background loop (`src/application/file_cleanup.rs`) — query `conversion_jobs` by `updated_at` + `status`, hapus storage + row
  - Config: `FILE_TTL_HOURS` (24), `DRAFT_TTL_HOURS` (1), `CLEANUP_INTERVAL_SECS` (3600)
  - Spawn di `src/lib.rs` saat startup (tokio::spawn + interval loop)
- **Storage Cloud** ✅ SELESAI
  - Integrasi S3-compatible storage (AWS S3 / MinIO / RustFS) via `aws-sdk-s3`
  - `S3StorageRepository` (`src/infrastructure/s3_storage_repository.rs`) — impl `StorageRepository` trait, Opsi B (PathBuf holds S3 object key)
  - Presigned URL untuk download — `presigned_download_url()` trait method + `S3_PRESIGN_TTL_SECS` config
  - Hybrid download: handler coba presigned URL (S3) → fallback proxy stream (local) via `Redirect::temporary`
  - `S3_PUBLIC_URL` untuk rewrite endpoint ke CDN/reverse-proxy
  - Config: `S3_ENDPOINT`, `S3_REGION`, `S3_ACCESS_KEY_ID`, `S3_SECRET_ACCESS_KEY`, `S3_BUCKET`, `S3_PUBLIC_URL`, `S3_PRESIGN_TTL_SECS`
  - Spec: `docs/spec-file-cleanup-and-s3-storage.md` · Findings: `docs/explorer-findings-file-cleanup-and-s3-storage.md` · ADR: `docs/adr/0004-`, `docs/adr/0005-`
  - Orchestration: Coordinator GLM-5.2 + Explorer Cursor Composer 2.5 Fast + Executor Droid (deepseek-v4-flash Max, skill:spec-driven-development) — coordinator fallback fix setelah executor corrupt file
- **Usage Quota per User**
  - Batasi jumlah konversi per hari / bulan
  - Endpoint `GET /api/v1/me/quota` untuk cek sisa kuota
- **Webhook Notification**
  - Kirim notifikasi ke URL user saat job selesai
  - `POST /api/v1/webhooks` — daftar webhook
- **Admin Panel API**
  - List semua user, jobs, activity logs (admin only)
  - Manual trigger cleanup
- **Security Audit**
  - Pastikan tidak ada path traversal pada file upload
  - Sanitasi nama file
  - Validasi magic bytes (bukan hanya ekstensi)
- **Load Testing** — pastikan API bisa handle concurrent requests
- **Docker & Docker Compose** setup untuk production
- **CI/CD Pipeline** — GitHub Actions untuk test & build

---

## 📌 Catatan & Keputusan Arsitektur


| Topik               | Keputusan                                                      |
| ------------------- | -------------------------------------------------------------- |
| **Konversi Engine** | ✅ `unoserver` (Podman container) + `unoconvert` (pipx, client) |
| **Mode Konversi**   | ✅ stdin → stdout pipe (tidak perlu file mount ke container)    |
| **Dev Setup**       | ✅ `podman run task-tools-unoserver:latest` port 2003           |
| **Prod Setup**      | `unoserver` di container Linux (sama, behavior identik)        |
| **Manipulasi PDF**  | `lopdf` — pure Rust (merge, split, compress, validasi)         |
| **Async Model**     | Upload → Draft → Queued → JobQueueWorker (SKIP LOCKED) → Done ✅ |
| **Storage**         | Local FS (dev) → S3-compatible / RustFS (prod, MVP 4)          |
| **Job Queue**       | PostgreSQL `SKIP LOCKED` (MVP 4 — semua job, persist) ✅         |
| **Auth**            | JWT (access + refresh token) ✅                                 |
| **API Style**       | REST + OpenAPI via utoipa ✅                                    |
| **DB**              | PostgreSQL via SQLx ✅                                          |


---

## 🔗 Referensi

- [Axum docs](https://docs.rs/axum)
- [SQLx docs](https://docs.rs/sqlx)
- [utoipa docs](https://docs.rs/utoipa)
- [lopdf](https://docs.rs/lopdf) — PDF manipulation in Rust
- [unoserver GitHub](https://github.com/unoconv/unoserver) — LibreOffice daemon via Python
- [unoconvert CLI docs](https://github.com/unoconv/unoserver#usage) — CLI binary untuk konversi
- [LibreOffice headless](https://help.libreoffice.org/latest/en-US/text/shared/guide/converting_files.html) — referensi format yang didukung
- [tokio::process docs](https://docs.rs/tokio/latest/tokio/process/index.html) — async subprocess di Rust

