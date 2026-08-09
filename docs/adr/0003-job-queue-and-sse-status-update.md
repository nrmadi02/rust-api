# 0003. Async Job Queue (PostgreSQL SKIP LOCKED) + Status Update via SSE

- Status: accepted
- Date: 2026-08-08

## Context

MVP 4 mengarahkan untuk memindahkan proses konversi ke background job queue yang persisten
dan menyediakan real-time status update. Saat ini task-tools memakai model:

- **Worker in-process** via `tokio::spawn` (`src/application/conversion_worker.rs:49,53`).
  Task berjalan di process Axum yang sama, dengan panic-handler yang mark job failed.
  **Tidak persisten saat restart** — kalau server restart di tengah konversi, job
  tergeletak di status `processing` selamanya (stuck).
- **Tidak ada `SKIP LOCKED`** di migration manapun (catatan TASKS.md "PostgreSQL SKIP LOCKED
  (MVP 1)" adalah aspirasi yang belum terimplementasi).
- **Tidak ada Redis / crate queue** di `Cargo.toml`.
- **Sebagian job synchronous** di handler, bukan lewat worker — `CompressPdf`, `MergePdf`,
  `ExtractPdfText`, `SplitPdf` return error "processed synchronously" di
  `conversion_worker.rs:102-107`. User tidak dapat feedback real-time untuk job-job ini.

### Opsi queue engine

**A. PostgreSQL queue (`FOR UPDATE SKIP LOCKED`)** — pakai tabel yang ada
(`conversion_jobs`) atau tabel `job_queue` baru, worker poll dan lock row. Nol dependency
baru (sqlx + Postgres sudah ada). Sesuai ADR-0002 (DB sendiri).

**B. Redis queue (apalis/BullMQ-style)** — broker Redis, built-in retries/scheduled.
Butuh Redis server + crate. Lebih cocok kalau berbagi infra Redis dengan TaskDesk, tapi
ADR-0002 memilih standalone.

### Opsi status update

**Polling** — frontend `GET /jobs/{id}` tiap N detik. Simpel, nol kode server baru.
**SSE** — server push via `text/event-stream`, real-time, satu arah, browser native
`EventSource` auto-reconnect.
**WebSocket** — dua arah, protocol upgrade, overkill untuk job status.

## Decision

- **Queue engine: Opsi A — PostgreSQL `SKIP LOCKED`** (tanpa Redis).
- **Status update: SSE** via Axum.

### Detail queue — PostgreSQL SKIP LOCKED

1. **Tidak menambah dependency** — pakai `sqlx` + Postgres yang sudah ada (ADR-0002).

2. **Worker loop**: background task (bisa di process yang sama dengan Axum, atau process
   terpisah) mempoll job dengan status `queued`:
   ```sql
   SELECT id FROM conversion_jobs
   WHERE status = 'queued'
   ORDER BY created_at
   FOR UPDATE SKIP LOCKED
   LIMIT 1;
   -- dalam transaksi yang sama: UPDATE status='processing', COMMIT
   ```
   `SKIP LOCKED` menjamin multiple worker concurrency-safe — tidak ada job diambil dua kali.

3. **Persisten saat restart**: job di DB dengan status eksplisit. Worker yang crash di tengah
   proses meninggalkan job `processing` — bisa di-reclaim via stale-detection (mis. job
   `processing` lebih dari X menit → reset ke `queued`, atau mark `failed`). Ini
   menutup lubang model `tokio::spawn` saat ini yang stuck-forever saat restart.

4. **Unifikasi job synchronous & asynchronous**: pindahkan `CompressPdf`/`MergePdf`/
   `ExtractPdfText`/`SplitPdf` ke queue juga, agar semua job punya lifecycle seragam
   (`queued → processing → done/failed`) dan dapat SSE update. Handler hanya create job +
   return `job_id`, tidak lagi proses inline.

5. **Horizontal scale**: multiple worker process/pod bisa berjalan (SKIP LOCKED
   concurrency-safe). Migrasi dari "single in-process worker" ke "N workers".

### Detail status update — SSE

1. **Endpoint baru** `GET /api/v1/convert/jobs/{id}/events` mengembalikan
   `text/event-stream` (via `axum::response::Sse`). Client pakai `EventSource` browser.

2. **Broadcast mechanism**: `tokio::sync::broadcast` channel keyed by `job_id`. Worker,
   setiap kali status berubah (`processing`/`done`/`failed`), `.send()` event ke channel.
   SSE endpoint subscribe ke channel job tersebut dan forward ke client.

3. **Auto-reconnect**: `EventSource` native reconnect otomatis kalau koneksi putus.
   Worker harus me-replay status terakhir saat client (re)connect (query DB untuk status
   current, kirim dulu, lalu subscribe channel).

4. **Cleanup**: SSE stream di-drop saat client disconnect (`Stream` di Axum mendeteksi).
   Channel per job_id di-cleanup setelah job `done`/`failed` + grace period.

5. **Consideration multi-instance**: kalau task-tools di-scale ke multiple pod, channel
   `tokio::broadcast` in-process tidak menjangkau worker di pod lain. Solusi: Redis pub/sub
   sebagai broker broadcast. **Untuk MVP (single-instance), `tokio::broadcast` cukup**;
   Redis pub/sub adalah upgrade path kalau nanti multi-instance.

### Dependency

- `Cargo.toml`: **tidak perlu tambahan untuk queue** (sqlx sudah ada). Untuk SSE, Axum
  sudah menyediakan `axum::response::sse` (no new crate). `tokio::sync::broadcast` sudah
  included di `tokio` dengan feature `sync` (saat ini `features = ["full"]`).
- **Tambahan untuk SSE stream construction** (terverifikasi belum ada, 2026-08-08):
  `futures-util = "0.3"`, `tokio-stream = "0.1"` (BroadcastStream wrapper),
  `async-stream = "0.1"` (stream! macro). Detail di blueprint
  `docs/spec-async-job-queue.md` §3.4.

## Consequences

- **Positif (queue)**: Job persisten saat restart — stuck-job bisa dideteksi & di-reclaim.
  Tidak ada dependency baru, konsisten dengan ADR-0002 (standalone, no Redis). Horizontal
  scale terbuka via SKIP LOCKED.
- **Positif (SSE)**: Real-time (ms latency), browser native auto-reconnect, HTTP biasa
  (CORS/proxy friendly), lebih hemat daripada polling untuk banyak client, lebih simpel
  daripada WebSocket.
- **Positif (unifikasi)**: Semua job (termasuk compress/merge/extract/split) punya
  lifecycle seragam dan dapat SSE — UX konsisten.
- **Negatif (queue)**: Polling-based worker ada delay kecil (mis. poll tiap 500ms-2s) —
  acceptable untuk konversi file. Bisa di-tune. Stale-job reclamation butuh logic tambahan.
- **Negatif (SSE)**: Koneksi long-lived per client (resource server). Broadcast in-process
  tidak menjangkau multi-instance (butuh Redis pub/sub saat scale). Worker harus me-replay
  status current saat client connect ulang.
- **Negatif (refaktor)**: job synchronous saat ini (compress/merge/extract/split) harus
  dipindah ke worker — merubah handler signature dan response (dari inline-result ke
  `job_id` + SSE/poll). Breaking change API untuk 4 endpoint itu; butuh koordinasi frontend.

## Open questions

1. Worker berjalan di **process yang sama** dengan Axum (background task startup), atau
   **process/binary terpisah** (mis. `task-tools-worker`)? Rekomendasi: sama dulu untuk
  MVP, pisah kalau butuh scale.
2. Stale-job reclamation: **threshold** berapa lama `processing` dianggap stuck?
   Rekomendasi: 2x timeout maksimum konversi (mis. 120s).
3. Poll interval worker: 500ms / 1s / 2s? Rekomendasi: 1s (balance latency vs DB load).
4. SSE channel cleanup: grace period berapa lama setelah `done`/`failed` sebelum channel
   di-drop? Rekomendasi: 60s.
5. Redis pub/sub untuk multi-instance: kapan diadopsi? Rekomendasi: saat task-tools
   di-scale >1 instance.

## Referensi

- ADR-0002: Strategi Database Standalone via Docker Compose
- `src/application/conversion_worker.rs` — worker in-process saat ini (`tokio::spawn`)
- `src/application/conversion.rs` — `enqueue_conversion_job` (status `queued`)
- `migrations/20260531070019_create_conversion_jobs.sql` — tabel `conversion_jobs`
- `src/domain/conversion_job.rs` — `ConversionJobRepository` trait
- PostgreSQL docs: [FOR UPDATE SKIP LOCKED](https://www.postgresql.org/docs/current/sql-select.html#SQL-FOR-UPDATE-SHARE)
- Axum SSE: [axum::response::sse](https://docs.rs/axum/latest/axum/response/sse/index.html)
