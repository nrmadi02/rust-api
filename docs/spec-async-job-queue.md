# Spesifikasi Implementasi: Async Job Queue + SSE Status Update (MVP 4)

> **Status**: Blueprint untuk handoff ke agent executor.
> **Tanggal**: 2026-08-08.
> **Referensi keputusan**: ADR-0003 (Queue: PostgreSQL SKIP LOCKED, Status: SSE).
> **Tujuan**: Pindahkan semua proses konversi ke background job queue persisten +
> endpoint SSE untuk real-time status update.

---

## 0. Status quo (yang akan diubah)

### 0.1 Model worker saat ini

- `src/application/conversion_worker.rs` — worker **in-process via `tokio::spawn`**.
  `enqueue_conversion_job` (di `conversion.rs:946-955`) membuat instance `ConversionWorker`
  lalu memanggil `worker.spawn(queued_job)` → spawn 2 task: satu menjalankan konversi,
  satu lagi watcher untuk panic/cancel handling.
- **Masalah**: job tidak persisten saat restart. Kalau server restart saat job `processing`,
  job stuck selamanya (tidak ada reclamation).
- **Tidak ada `SKIP LOCKED`** di migration manapun — catatan TASKS.md "PostgreSQL SKIP LOCKED
  (MVP 1)" tidak terimplementasi.

### 0.2 Dua kelas job yang harus di-unifikasi

| Kelas | Job types | Model saat ini |
|---|---|---|
| **Async (draft→queue→worker)** | PdfToWord, WordToPdf, ImageToPdf, PdfToImage, PdfToExcel, ExcelToPdf, PptToPdf, PdfToPpt | Upload → Draft → `enqueue_conversion_job` → `worker.spawn` |
| **Synchronous (inline)** | CompressPdf, MergePdf, ExtractPdfText, SplitPdf | Handler proses langsung, return result + download_url di response sama |

Bukti: `conversion_worker.rs:102-107` return error `"processed synchronously"` untuk
empat job synchronous:
```rust
JobType::CompressPdf => Err("CompressPdf jobs are processed synchronously".into()),
JobType::MergePdf => Err("MergePdf jobs are processed synchronously".into()),
JobType::ExtractPdfText => Err("ExtractPdfText jobs are processed synchronously".into()),
JobType::SplitPdf => Err("SplitPdf jobs are processed synchronously".into()),
```

**Sasaran MVP 4**: kedua kelas disatukan ke lifecycle seragam
`Draft → Queued → Processing → Done/Failed`, semua diambil oleh worker loop SKIP LOCKED,
semua dapat SSE update.

---

## 1. Desain arsitektur

```
┌────────────┐  POST /convert/...     ┌──────────────────────┐
│  Client    │ ─────────────────────▶ │  Axum handler        │
│ (EventSrc) │ ◀───────────────────── │  (create Draft job)  │
└─────┬──────┘  202 { job_id }        └──────────────────────┘
      │                                          │ DB INSERT status=draft
      │                                          ▼
      │  POST /convert/jobs/{id}/confirm  ┌──────────────────────┐
      │ ─────────────────────────────────▶│  confirm handler     │
      │ ◀─────────────────────────────────│  (Draft → Queued)    │
      │  202 { job_id, status: queued }  └──────────────────────┘
      │
      │  GET /convert/jobs/{id}/events   ┌──────────────────────┐
      │ ─────────────────────────────▶  │  SSE endpoint        │
      │ ◀════════════════════════════════│  (subscribe channel) │
      │  data: {"status":"processing"}   │                      │
      │  data: {"status":"done"}         └──────────────────────┘
      │                                          ▲
      │                                          │ broadcast on status change
      │                                          │
      │                                 ┌──────────────────────┐
      │                                 │  Worker loop         │
      │                                 │  (SKIP LOCKED poll)  │
      │                                 │  processing → done   │
      │                                 └──────────────────────┘
```

### Komponen baru

1. **`JobQueueWorker`** (`src/application/job_queue_worker.rs`) — background task yang
   mempoll `conversion_jobs` dengan `SKIP LOCKED`, menjalankan konversi, update status +
   broadcast event.
2. **`JobEventBroadcaster`** (`src/application/job_events.rs`) — pembungkus
   `tokio::sync::broadcast` keyed by `job_id`, untuk SSE.
3. **SSE handler** (`src/presentation/handlers/job_events.rs`) — endpoint
   `GET /api/v1/convert/jobs/{id}/events` mengembalikan `text/event-stream`.
4. **Repository method baru** `claim_next_queued()` (`FOR UPDATE SKIP LOCKED`).
5. **Stale-job reclamation** — startup task / periodic task yang reset job `processing`
   yang stale (> threshold) kembali ke `queued`.

### Komponen yang diubah

6. **`enqueue_conversion_job`** (`conversion.rs:916-958`) — **hapus** `worker.spawn(...)`.
   Cukup update status ke `Queued`. Worker loop yang akan mengambilnya.
7. **Empat handler synchronous** (`upload_compress_pdf`, `upload_merge_pdf`,
   `upload_extract_pdf_text`, `upload_split_pdf`) — ubah menjadi create Draft + return
   `job_id` (async pattern), hapus proses inline.
8. **Empat service method** (`compress_pdf`, `merge_pdf`, `extract_pdf_text`,
   `split_pdf` di `conversion.rs`) — pecah jadi: (a) `create_*_draft` (upload + save +
   create job Draft), (b) logic konversi pindah ke `JobQueueWorker`.
9. **`AppState`** — tambah `job_event_broadcaster: Arc<JobEventBroadcaster>`.
10. **`lib.rs` `run()`** — spawn `JobQueueWorker` di startup.

---

## 2. Kontrak status & event

### 2.1 Lifecycle job (sudah ada di domain)

```
Draft ──(confirm)──▶ Queued ──(worker claim)──▶ Processing ──┬──▶ Done
                                                              └──▶ Failed
```

`JobStatus` enum sudah lengkap (`Draft`/`Queued`/`Processing`/`Done`/`Failed`).
`can_enqueue()` (Draft only) dan `is_terminal()` (Done/Failed) sudah ada di
`conversion_job.rs:108-114`.

### 2.2 Format SSE event

```
event: status
data: {"job_id":"...","status":"processing","updated_at":"..."}

event: status
data: {"job_id":"...","status":"done","output_file":"...","duration_ms":1234}

event: status
data: {"job_id":"...","status":"failed","error_message":"..."}
```

Pada saat client connect, **replay status terakhir dari DB dulu** (query `find_by_id`),
lalu subscribe channel. Ini menangani race condition: job mungkin sudah `done` sebelum
client subscribe.

### 2.3 JobEventBroadcaster

```rust
// src/application/job_events.rs
use std::collections::HashMap;
use std::sync::Arc;
use tokio::sync::{broadcast, RwLock};
use uuid::Uuid;

#[derive(Clone, Debug, Serialize)]
pub struct JobStatusEvent {
    pub job_id: Uuid,
    pub status: String,           // "queued" | "processing" | "done" | "failed"
    pub output_file: Option<String>,
    pub error_message: Option<String>,
    pub duration_ms: Option<i32>,
    pub updated_at: chrono::DateTime<chrono::Utc>,
}

pub struct JobEventBroadcaster {
    // channel per job_id; dibuat on-demand, di-cleanup setelah terminal + grace
    channels: RwLock<HashMap<Uuid, broadcast::Sender<JobStatusEvent>>>,
    capacity: usize,
}

impl JobEventBroadcaster {
    pub fn new(capacity: usize) -> Self { ... }

    /// Subscribe ke job. Membuat channel kalau belum ada.
    pub async fn subscribe(&self, job_id: Uuid) -> broadcast::Receiver<JobStatusEvent> { ... }

    /// Broadcast event. No-op kalau tidak ada subscriber.
    pub async fn broadcast(&self, event: JobStatusEvent) { ... }

    /// Hapus channel untuk job (dipanggil setelah grace period terminal).
    pub async fn cleanup(&self, job_id: Uuid) { ... }
}
```

Capacity channel: 16 (cukup untuk beberapa event + buffering reconnect).

---

## 3. Detail implementasi per komponen

### 3.1 Repository method baru: `claim_next_queued`

Tambah ke trait `ConversionJobRepository` (`conversion_job.rs:206`):

```rust
/// Claim satu job berstatus Queued secara atomic (FOR UPDATE SKIP LOCKED).
/// Mengubah status ke Processing dalam transaksi yang sama. Return None kalau antrian kosong.
async fn claim_next_queued(&self) -> Result<Option<ConversionJob>, DynError>;
```

Implementasi di `infrastructure/conversion_job_repository.rs`:

```rust
async fn claim_next_queued(&self) -> Result<Option<ConversionJob>, DynError> {
    let mut tx = self.pool.begin().await?;

    let row = sqlx::query_as!(
        ConversionJob,
        r#"
        SELECT
            id,
            user_id,
            job_type as "job_type: JobType",
            status as "status: JobStatus",
            input_file,
            output_file,
            error_message,
            duration_ms,
            created_at,
            updated_at
        FROM conversion_jobs
        WHERE status = 'queued'
        ORDER BY created_at
        FOR UPDATE SKIP LOCKED
        LIMIT 1
        "#,
    )
    .fetch_optional(&mut *tx)
    .await?;

    let Some(job) = row else {
        tx.commit().await?;
        return Ok(None);
    };

    // Tandai processing dalam transaksi yang sama
    sqlx::query!(
        r#"
        UPDATE conversion_jobs
        SET status = 'processing', updated_at = NOW()
        WHERE id = $1
        "#,
        job.id,
    )
    .execute(&mut *tx)
    .await?;

    tx.commit().await?;

    // Return job dengan status Processing (reconstruct, atau SELECT lagi di tx)
    let mut claimed = job;
    claimed.status = JobStatus::Processing;
    Ok(Some(claimed))
}
```

> **Catatan**: `query_as!` query macro sqlx butuh kolom match struct persis. Kalau ada
> type inference issue, gunakan `query_as_unchecked!` atau query manual dengan
> `.map(|row: PgRow| ConversionJob::from_row(&row).unwrap())`.

### 3.2 `JobQueueWorker` (background loop)

File baru `src/application/job_queue_worker.rs`:

```rust
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::time::sleep;

use crate::application::conversion::{Converters, FileValidators};
use crate::application::job_events::{JobEventBroadcaster, JobStatusEvent};
use crate::domain::conversion_job::{
    ConversionJob, ConversionJobRepository, JobStatus, JobType, UnoConverter,
};
use crate::domain::image_to_pdf_converter::ImageToPdfConverter;
use crate::domain::pdf_to_image_converter::PdfToImageConverter;
use crate::domain::storage::StorageRepository;
use std::path::PathBuf;

pub struct JobQueueWorker {
    job_repo: Arc<dyn ConversionJobRepository>,
    storage: Arc<dyn StorageRepository>,
    broadcaster: Arc<JobEventBroadcaster>,
    // ... converters + validators (reuse struct dari ConversionService, atau inject)
    uno_converter: Arc<dyn UnoConverter>,
    image_to_pdf_converter: Arc<dyn ImageToPdfConverter>,
    pdf_to_image_converter: Arc<dyn PdfToImageConverter>,
    storage_base_path: PathBuf,
    poll_interval: Duration,
}

impl JobQueueWorker {
    /// Jalankan worker loop selamanya. Panggil dengan tokio::spawn di startup.
    pub async fn run(self) {
        log::info!("JobQueueWorker started, poll_interval={:?}", self.poll_interval);
        loop {
            match self.job_repo.claim_next_queued().await {
                Ok(Some(job)) => {
                    let worker = self.clone();
                    // Pilihan: proses serial (satu job pada satu waktu) atau spawn per-job.
                    // Untuk MVP: serial dulu (sederhana, kontrol konkurensi unoserver).
                    worker.process_job(job).await;
                }
                Ok(None) => {
                    sleep(self.poll_interval).await;
                }
                Err(e) => {
                    log::error!("JobQueueWorker claim error: {}. Retrying in 1s.", e);
                    sleep(Duration::from_secs(1)).await;
                }
            }
        }
    }

    async fn process_job(&self, mut job: ConversionJob) {
        let start = Instant::now();
        // Broadcast event processing
        self.broadcast_status(&job, None, None, None).await;

        let result = self.execute_conversion(&job).await;

        match result {
            Ok(output_relative) => {
                let duration_ms = start.elapsed().as_millis() as i32;
                job.status = JobStatus::Done;
                job.output_file = Some(output_relative);
                job.duration_ms = Some(duration_ms);

                if let Err(e) = self.job_repo.update_status(
                    job.id, JobStatus::Done,
                    job.output_file.as_deref(), None, Some(duration_ms),
                ).await {
                    log::error!("Failed to mark job {} done: {}", job.id, e);
                }
                self.broadcast_status(&job, None, None, Some(duration_ms)).await;
            }
            Err(err) => {
                let duration_ms = start.elapsed().as_millis() as i32;
                let msg = err.to_string();
                if let Err(e) = self.job_repo.update_status(
                    job.id, JobStatus::Failed, None, Some(&msg), Some(duration_ms),
                ).await {
                    log::error!("Failed to mark job {} failed: {}", job.id, e);
                }
                job.status = JobStatus::Failed;
                job.error_message = Some(msg);
                self.broadcast_status(&job, None, None, Some(duration_ms)).await;
            }
        }
    }

    /// Dispatch ke converter yang sesuai berdasarkan job_type.
    /// Ini menyatukan logic yang sebelumnya terpencar: async jobs (dari ConversionWorker)
    /// dan synchronous jobs (dari conversion.rs compress/merge/extract/split).
    async fn execute_conversion(&self, job: &ConversionJob)
        -> Result<String, Box<dyn std::error::Error + Send + Sync>>
    {
        let output_relative = self.storage.output_relative_path(job.id, job.job_type);
        let output_path = self.storage_base_path.join(&output_relative);

        match job.job_type {
            JobType::PdfToWord | JobType::WordToPdf | JobType::PdfToExcel
            | JobType::ExcelToPdf | JobType::PptToPdf | JobType::PdfToPpt => {
                let input_path = self.storage_base_path.join(&job.input_file);
                self.uno_converter.convert(&input_path, &output_path, &job.job_type).await?;
            }
            JobType::ImageToPdf => {
                let image_dir = self.storage_base_path.join(&job.input_file);
                self.convert_images(&image_dir, &output_path)?;
            }
            JobType::PdfToImage => {
                let input_path = self.storage_base_path.join(&job.input_file);
                self.convert_pdf_to_images(&input_path, job.id, &output_path)?;
            }
            JobType::CompressPdf => {
                // Pindahan dari conversion.rs::compress_pdf logic.
                // NOTE: perlu metadata level/ranges/order disimpan di job.
                // Lihat §4 tentang job metadata.
                self.run_compress(job).await?;
            }
            JobType::MergePdf => {
                self.run_merge(job).await?;
            }
            JobType::ExtractPdfText => {
                self.run_extract_text(job).await?;
            }
            JobType::SplitPdf => {
                self.run_split(job).await?;
            }
        }
        Ok(output_relative)
    }

    async fn broadcast_status(&self, job: &ConversionJob,
        _output: Option<&str>, _err: Option<&str>, _dur: Option<i32>) {
        let event = JobStatusEvent {
            job_id: job.id,
            status: job.status.as_str().to_string(),
            output_file: job.output_file.clone(),
            error_message: job.error_message.clone(),
            duration_ms: job.duration_ms,
            updated_at: chrono::Utc::now(),
        };
        self.broadcaster.broadcast(event).await;
    }

    // convert_images, convert_pdf_to_images: pindahkan dari conversion_worker.rs (tidak berubah).
    // run_compress, run_merge, run_extract_text, run_split: pindahkan logic dari
    // conversion.rs::compress_pdf/merge_pdf/extract_pdf_text/split_pdf (bagian konversinya saja).
}

impl Clone for JobQueueWorker { /* clone Arc fields */ }
```

### 3.3 Stale-job reclamation

Job `processing` yang stale (worker crash) harus di-reclaim. Dua opsi (pilih salah satu,
implementasikan di startup):

**Opsi A — startup sweep** (paling simpel untuk MVP):
```rust
async fn reclaim_stale_jobs(repo: &dyn ConversionJobRepository, threshold: Duration) {
    // Reset semua job 'processing' dengan updated_at < now - threshold kembali ke 'queued'
    sqlx::query!(
        r#"UPDATE conversion_jobs SET status='queued', updated_at=NOW()
           WHERE status='processing' AND updated_at < NOW() - ($1 || ' seconds')::interval"#,
        threshold.as_secs().to_string(),
    ).execute(pool).await;
}
```
Panggil di `lib.rs::run()` sebelum spawn worker. Threshold: **120 detik** (2x timeout
unoserver default 60s).

**Opsi B — periodic task** (lebih robust):
Spawn task yang tiap 60s menjalankan query di atas. Rekomendasi untuk production.

### 3.4 SSE handler

File baru `src/presentation/handlers/job_events.rs`:

```rust
use axum::{
    extract::{Path, State},
    response::sse::{Event, KeepAlive, Sse},
    Error as AxumError,
};
use futures_util::stream::{self, Stream};
use std::convert::Infallible;
use tokio_stream::wrappers::BroadcastStream;
use uuid::Uuid;

use crate::presentation::middleware::auth::AuthUser;
use crate::presentation::state::AppState;

/// GET /api/v1/convert/jobs/{id}/events — SSE stream status update.
///
/// 1. Verifikasi ownership (job.user_id == auth.user_id)
/// 2. Replay status terakhir dari DB (race: job mungkin sudah terminal)
/// 3. Subscribe broadcaster; kalau sudah terminal, close stream setelah replay
pub async fn stream_job_events(
    auth: AuthUser,
    State(state): State<AppState>,
    Path(job_id): Path<Uuid>,
) -> Result<Sse<impl Stream<Item = Result<Event, AxumError>>>, AppError> {
    // 1. Ownership check
    let job = state.conversion_service
        .get_conversion_job_status(job_id, auth.user_id).await
        .map_err(|_| AppError::NotFound)?;  // 404 covers both not-found & not-owner

    // 2. Replay status terakhir sebagai event pertama
    let initial_event = JobStatusEvent { /* dari job */ };

    // 3. Subscribe (atau tutup kalau sudah terminal)
    let is_terminal = job.status.is_terminal();
    let rx = state.job_event_broadcaster.subscribe(job_id).await;
    let broadcast_stream = BroadcastStream::new(rx)
        .filter_map(|res| async move { res.ok() });

    let stream = async_stream::stream! {
        // Emit initial status
        yield Ok(Event::default()
            .event("status")
            .json_data(&initial_event)
            .unwrap());

        if is_terminal {
            yield Ok(Event::default().event("end").data("stream closed (terminal)"));
            return;
        }

        // Forward broadcast events
        for await event in broadcast_stream {
            yield Ok(Event::default()
                .event("status")
                .json_data(&event)
                .unwrap());
            if event.status == "done" || event.status == "failed" {
                yield Ok(Event::default().event("end").data("stream closed"));
                break;
            }
        }
    };

    Ok(Sse::new(stream).keep_alive(KeepAlive::default()))
}
```

Dependencies: **ketiga crate belum ada** (terverifikasi 2026-08-08), wajib tambah ke Cargo.toml:
```toml
futures-util = "0.3"
tokio-stream = "0.1"     # untuk BroadcastStream wrapper
async-stream = "0.3"     # untuk stream! macro membangun SSE stream
```
`tokio` sudah `features = ["full"]` (sudah ada `sync` untuk `broadcast`).

### 3.5 Route SSE

Di `src/presentation/router.rs`, tambah ke `protected`:
```rust
.route(
    "/api/v1/convert/jobs/{id}/events",
    get(conversion::stream_job_events),  // atau job_events::stream_job_events
)
```

> Catatan: Axum SSE memerlukan `get` handler (long-lived). Pastikan tidak ada timeout
> layer yang membunuh koneksi. `tower_governor` hanya di route auth, jadi aman.

---

## 4. Job metadata untuk compress/merge/extract/split

**Masalah**: job synchronous saat ini (compress/merge/extract/split) punya parameter yang
tidak tersimpan di `ConversionJob`:
- `CompressPdf` → `level: CompressionLevel` (low/medium/high)
- `MergePdf` → `order: Option<Vec<usize>>`
- `SplitPdf` → `ranges: Vec<...>`
- `ExtractPdfText` → tidak ada parameter tambahan

Worker butuh parameter ini saat memproses. Dua opsi:

**Opsi A — kolom `metadata JSONB`** (Recommended):
```sql
ALTER TABLE conversion_jobs ADD COLUMN metadata JSONB;
```
Worker baca `job.metadata` saat dispatch. Contoh:
```json
{ "level": "medium" }
{ "order": [2, 0, 1] }
{ "ranges": "1-3,5-7,10" }
```

**Opsi B — kolom dedicated** (`compression_level TEXT`, `page_ranges TEXT`, dll).
Lebih rigid, lebih banyak kolom.

Rekomendasi **Opsi A** (fleksibel, sesuai pola JSONB yang sudah ada di `activity_logs.metadata`).

---

## 5. File-by-file blueprint

### 5.1 File BARU

| File | Isi |
|---|---|
| `migrations/20260808XXXXXX_add_metadata_to_conversion_jobs.sql` | `ALTER TABLE conversion_jobs ADD COLUMN metadata JSONB;` |
| `src/application/job_events.rs` | `JobEventBroadcaster`, `JobStatusEvent` |
| `src/application/job_queue_worker.rs` | `JobQueueWorker` (loop + dispatch) |
| `src/presentation/handlers/job_events.rs` | SSE handler `stream_job_events` |

### 5.2 File UBAH

| File | Perubahan |
|---|---|
| `Cargo.toml` | Tambah `futures-util`, `tokio-stream`, `async-stream` (verifikasi dulu, mungkin sudah ada via tokio features) |
| `src/domain/conversion_job.rs` | Tambah field `metadata: Option<serde_json::Value>` ke `ConversionJob`. Tambah method `claim_next_queued` ke trait `ConversionJobRepository` |
| `src/infrastructure/conversion_job_repository.rs` | Implementasi `claim_next_queued` (FOR UPDATE SKIP LOCKED). Tambah kolom `metadata` di SELECT/INSERT di semua query `query_as!` |
| `src/application/conversion.rs` | `enqueue_conversion_job`: hapus `worker.spawn(...)`, cukup set Queued. Pecah `compress_pdf`/`merge_pdf`/`extract_pdf_text`/`split_pdf` jadi `create_*_draft` (upload+save+create Draft dengan metadata) + pindahkan logic konversi ke `JobQueueWorker` |
| `src/application/conversion_worker.rs` | **Hapus atau kosongkan** — logic pindah ke `job_queue_worker.rs`. Pertahankan sebagai deprecated stub kalau ada referensi lain, atau hapus total |
| `src/application/mod.rs` | Daftarkan modul baru `job_events`, `job_queue_worker` |
| `src/presentation/state.rs` | Tambah `job_event_broadcaster: Arc<JobEventBroadcaster>` ke `AppState` |
| `src/presentation/handlers/conversion.rs` | 4 handler synchronous (`upload_compress_pdf`, `upload_merge_pdf`, `upload_extract_pdf_text`, `upload_split_pdf`) ubah ke pola async: create Draft → return `job_id`. Hapus proses inline |
| `src/presentation/handlers/mod.rs` | Daftarkan `job_events` |
| `src/presentation/router.rs` | Tambah route `/api/v1/convert/jobs/{id}/events` (GET, SSE) |
| `src/presentation/dto/conversion.rs` | 4 response DTO synchronous (`CompressPdfResponse` dll) ubah jadi `CreateJobResponse { job_id, status: "draft" }`. Pertahankan field statistik (size, ratio) untuk di-fetch via SSE/GET nanti, atau drop |
| `src/lib.rs` | `run()`: bangun `JobEventBroadcaster`, spawn `JobQueueWorker`, panggil `reclaim_stale_jobs` di startup. Inject broadcaster ke `AppState` |
| `src/presentation/openapi.rs` | Daftarkan path SSE baru + update deskripsi 4 endpoint yang jadi async |

### 5.3 File TESTS

| File | Perubahan |
|---|---|
| `tests/conversion_use_cases.rs` | Update test untuk `enqueue_conversion_job` (tidak lagi spawn worker, cukup set Queued). Update test untuk compress/merge/extract/split (sekarang return Draft, bukan result inline) |
| `tests/support/mocks.rs` | Mock `ConversionJobRepository`: implementasi `claim_next_queued` (return None atau job test). Tambah field `metadata` |
| `tests/api_integration.rs` | Test SSE endpoint (dapat pakai reqwest dengan streaming, atau skip di integration & unit-test broadcaster terpisah). Update test untuk 4 endpoint synchronous → assert response 202 + job_id, bukan 200 + result |
| `tests/support/app.rs` | Tambah `job_event_broadcaster` ke test AppState |

---

## 6. Build sequence (urutan kerja)

Dipecah agar kompilabel di tiap milestone. **Wajib `cargo build` + `cargo test` lulus
antar milestone.**

### Milestone A — Foundation (data layer)
1. **Migration** `add_metadata_to_conversion_jobs.sql`.
2. **Domain** `conversion_job.rs`: tambah field `metadata`, method `claim_next_queued` ke trait.
3. **Infrastructure** `conversion_job_repository.rs`: implementasi `claim_next_queued`
   (SKIP LOCKED), update semua `query_as!` untuk include `metadata`.
4. `cargo build` + `cargo test`.

### Milestone B — Event broadcaster
5. **`src/application/job_events.rs`** BARU: `JobEventBroadcaster` + `JobStatusEvent`.
6. Daftarkan modul di `application/mod.rs`.
7. Unit test: broadcast + subscribe (synchronous, tanpa HTTP).
8. `cargo test`.

### Milestone C — Worker
9. **`src/application/job_queue_worker.rs`** BARU: `JobQueueWorker` (pindahkan logic dari
   `conversion_worker.rs` + tambah dispatch compress/merge/extract/split).
10. **`conversion_worker.rs`**: hapus/empty (logic sudah pindah).
11. **`conversion.rs::enqueue_conversion_job`**: hapus `worker.spawn`, cukup set Queued.
12. **`lib.rs::run()`**: bangun broadcaster, spawn worker di startup, jalankan
    `reclaim_stale_jobs`.
13. **`AppState`**: tambah `job_event_broadcaster`.
14. `cargo build` + `cargo test` (test worker loop dengan mock repo).

### Milestone D — Unifikasi 4 job synchronous
15. **`conversion.rs`**: pecah `compress_pdf`/`merge_pdf`/`extract_pdf_text`/`split_pdf`
    menjadi `create_*_draft` + pindah logic ke `JobQueueWorker::run_compress` dll.
16. **`handlers/conversion.rs`**: 4 handler ubah ke pola async (create Draft → return job_id).
17. **DTO**: update 4 response DTO.
18. Update tests.
19. `cargo test`.

### Milestone E — SSE
20. **`handlers/job_events.rs`** BARU: SSE handler.
21. **`router.rs`**: tambah route events.
22. **`openapi.rs`**: daftarkan path.
23. Integration test SSE (atau manual test via curl).
24. `cargo test`.

### Milestone F — Cleanup & verify
25. Hapus dead code (`ConversionWorker` kalau sudah kosong).
26. Full `cargo test`.
27. Manual end-to-end: upload → confirm → SSE stream → done.

---

## 7. Konfigurasi baru

Tambah ke `src/config/env.rs` `Config` struct:

```rust
#[validate(range(min = 100, max = 60000))]
pub worker_poll_interval_ms: u64,        // default 1000

#[validate(range(min = 10, max = 3600))]
pub worker_stale_job_threshold_secs: u64, // default 120

#[validate(range(min = 1, max = 32))]
pub worker_concurrency: u32,              // default 1 (serial), MVP kelak naikkan
```

`.env`:
```
WORKER_POLL_INTERVAL_MS=1000
WORKER_STALE_JOB_THRESHOLD_SECS=120
WORKER_CONCURRENCY=1
```

---

## 8. API contract changes (breaking!)

### Sebelum (compress/merge/extract/split synchronous)

```http
POST /api/v1/tools/compress-pdf
Content-Type: multipart/form-data

HTTP/1.1 200 OK
{ "data": { "job_id": "...", "original_size_bytes": ..., "compressed_size_bytes": ..., "download_url": "..." } }
```

### Sesudah (async, seragam dengan konversi lain)

```http
POST /api/v1/tools/compress-pdf
Content-Type: multipart/form-data

HTTP/1.1 202 Accepted
{ "data": { "job_id": "...", "status": "draft" } }
```

User confirm:
```http
POST /api/v1/convert/jobs/{id}/confirm
HTTP/1.1 202 Accepted
{ "data": { "job_id": "...", "status": "queued" } }
```

User subscribe SSE:
```http
GET /api/v1/convert/jobs/{id}/events
Accept: text/event-stream

HTTP/1.1 200 OK
Content-Type: text/event-stream

event: status
data: {"job_id":"...","status":"processing"}

event: status
data: {"job_id":"...","status":"done","duration_ms":1234}
```

> ⚠️ **Breaking change frontend**. Statistik (size, ratio, page_count) yang sebelumnya
> di response upload, sekarang tidak tersedia di response upload. Opsi:
> (a) sertakan di event SSE saat `done`, atau (b) client GET `/jobs/{id}` setelah `done`
> untuk detail. Rekomendasi: (a) — kaya kan event `done` dengan field statistik di
> `metadata` atau tambah field di `JobStatusEvent`.

---

## 9. Risiko & mitigasi

| Risiko | Mitigasi |
|---|---|
| `query_as!` macro sqlx error kalau `metadata` NULLable dengan type complex | Pakai `Option<serde_json::Value>` + bind `JSONB` dengan `$1::jsonb`; verifikasi macro hint |
| Worker serial jadi bottleneck kalau banyak job uno sekaligus | MVP: OK (1 worker). Naikkan `WORKER_CONCURRENCY` nanti; uno ada overhead startup, serial lebih aman |
| SSE koneksi long-lived memakan resource | Keep-alive Axum + cleanup channel setelah terminal. Monitor connection count di prod |
| Stale-job reclamation restart-in-progress job yang masih jalan | Threshold 120s > timeout uno 60s, aman. Tapi worker crash mid-job → file output parsial. Tambah cleanup file output parsial di reclaim (opsional) |
| Broadcast in-process tidak menjangkau multi-instance | MVP single-instance OK. Upgrade path: Redis pub/sub (catat di ADR-0003 open questions) |
| Race: client subscribe setelah job done | Replay status dari DB sebagai event pertama (sudah di desain §3.4) |
| 4 endpoint synchronous breaking change | Dokumentasi migration guide + koordinasi frontend TaskDesk |
| Panic di worker matikan loop seluruhnya | Bungkus `process_job` dengan `catch_unwind` atau task terpisah agar panic 1 job tidak kill loop |

---

## 10. Open questions untuk executor

1. **Worker: serial (1 job pada satu waktu) atau spawn per-job (concurrent)?**
   Rekomendasi MVP: serial (`process_job` langsung di loop). Concurrent naik kalau butuh.
2. **Statistik (size/ratio/page_count) kapan dikirim ke client?**
   Rekomendasi: kaya kan event `done` dengan field tambahan di `JobStatusEvent`.
3. **`ConversionWorker` lama dihapus total atau pertahankan sebagai deprecated?**
   Rekomendasi: hapus (logic 100% pindah). Hapus juga `spawn` method.
4. **Stale reclamation: startup-only atau periodic?**
   Rekomendasi MVP: startup-only + periodic 60s (ringan).
5. **Migration `metadata` column: nullable atau NOT NULL dengan default `{}`?**
   Rekomendasi: nullable (job async lama tidak butuh metadata).

---

## 11. Referensi

### ADR
- ADR-0003: Job Queue (PostgreSQL SKIP LOCKED) + SSE Status Update

### Kode sumber relevan (status quo)
- `src/application/conversion_worker.rs` — worker in-process lama (`tokio::spawn`)
- `src/application/conversion.rs:916-958` — `enqueue_conversion_job` (spawn worker)
- `src/application/conversion.rs:459-553` — `compress_pdf` (logic synchronous)
- `src/application/conversion.rs:555+` — `merge_pdf`, `extract_pdf_text`, `split_pdf`
- `src/domain/conversion_job.rs:206-225` — `ConversionJobRepository` trait
- `src/infrastructure/conversion_job_repository.rs` — SQLx impl
- `src/presentation/handlers/conversion.rs:564-720` — 4 handler synchronous
- `src/presentation/state.rs` — `AppState`
- `src/lib.rs:43-124` — `run()` startup

### Dokumentasi eksternal
- PostgreSQL `FOR UPDATE SKIP LOCKED`: https://www.postgresql.org/docs/current/sql-select.html#SQL-FOR-UPDATE-SHARE
- Axum SSE: https://docs.rs/axum/latest/axum/response/sse/index.html
- tokio broadcast: https://docs.rs/tokio/latest/tokio/sync/broadcast/index.html
