# 0004. File Cleanup via Internal Periodic Task

- Status: accepted
- Date: 2026-08-08

## Context

File hasil konversi (input + output) disimpan di storage (local FS sekarang, S3/RustFS di
ADR-0005). Tanpa cleanup, storage tumbuh tanpa batas. Dua kategori file perlu dihapus:

1. **File job terminal yang sudah lama** — setelah download, file output dan input tidak
   lagi dibutuhkan. Aturan bisnis: hapus > 24 jam setelah job terminal (`done`/`failed`).
2. **Draft yang belum dikonfirmasi** — user upload tapi tidak pernah confirm. Ini nyangkut
   di status `draft`, memakan storage tanpa pernah diproses. Aturan: hapus draft > 1 jam
   yang tidak dikonfirmasi.

Konfigurasi `FILE_TTL_HOURS` (default 24) sudah ada di `src/config/env.rs:45-46` tapi **belum
dipakai di mana pun** (grep `file_ttl_hours` hanya muncul di config). Cleanup belum
diimplementasi sama sekali.

### Opsi trigger cleanup

**A. Internal periodic task** — background task di process task-tools (sama pola dengan
   stale-job reclaimer di ADR-0003). Query DB tiap interval, hapus file + row. Otonom.

**B. External cron + admin API** — cron eksternal (Coolify cron / k8s CronJob) call admin
   endpoint `/api/v1/admin/cleanup`. task-tools tetap stateless.

**C. Keduanya** — admin API ada (manual trigger), periodic task internal jalan otomatis.

## Decision

Adopsi **opsi A: internal periodic task**. Cleanup berjalan sebagai background task di
process task-tools, sama seperti stale-job reclaimer (ADR-0003). Tidak butuh infra eksternal.

### Detail kebijakan cleanup

| Kategori | Kondisi | Aksi |
|---|---|---|
| Job terminal (lama) | `status IN ('done','failed')` DAN `updated_at < NOW() - FILE_TTL_HOURS` | Hapus file storage (input+output) + hapus row DB |
| Draft stale | `status = 'draft'` DAN `updated_at < NOW() - DRAFT_TTL_HOURS` (default 1) | Hapus file storage + hapus row DB |

Kedua kategori menjalankan `StorageRepository::delete_job_files(user_id, job_id)` lalu
`DELETE FROM conversion_jobs WHERE id = $1`. File page images (untuk pdf-to-image) juga
terhapus karena berada di `outputs/{job_id}/`.

### Konfigurasi baru

`FILE_TTL_HOURS` (sudah ada, default 24) + baru:
```rust
pub draft_ttl_hours: u64,           // default 1
pub cleanup_interval_secs: u64,     // default 3600 (1 jam)
```

### Detail implementasi

Background task `FileCleanupTask` di `src/application/file_cleanup.rs`. Di-spawn di startup
(`lib.rs`) bersama worker dan stale reclaimer. Query DB tiap `cleanup_interval_secs`:

```sql
-- Job terminal yang sudah lama
SELECT id, user_id FROM conversion_jobs
WHERE status IN ('done','failed')
  AND updated_at < NOW() - ($1 || ' hours')::interval;

-- Draft stale
SELECT id, user_id FROM conversion_jobs
WHERE status = 'draft'
  AND updated_at < NOW() - ($2 || ' hours')::interval;
```

Untuk setiap row: `storage.delete_job_files(user_id, job_id)` lalu
`DELETE FROM conversion_jobs WHERE id = $1`. Log count file yang dihapus. Tangani error
per-file (lanjut ke berikutnya, jangan abort loop).

### Pertimbangan

- **Race dengan download**: job yang sedang di-download saat cleanup berjalan. Mitigasi:
  TTL 24 jam memberi buffer besar; download biasanya selesai dalam detik. Cleanup query
  `updated_at` (status transisi), bukan `created_at`, jadi job yang baru saja `done` aman.
- **Race dengan worker**: job `processing` tidak termasuk dalam query cleanup (hanya
  `done`/`failed`/`draft`), jadi tidak konflik dengan worker aktif. Stale reclaimer
  (ADR-0003) menangani job `processing` yang stuck.
- **Aktivitas log**: row `activity_logs` yang mereferensikan job yang dihapus tetap ada
  (tidak cascade). Ini acceptable — log adalah history, bukan FK ke file. `resource_id`
  di activity log menjadi dangling reference tapi tetap bisa dibaca (UUID string).

## Consequences

- **Positif**: Storage tidak tumbuh tanpa batas. Otonom, tidak butuh infra eksternal.
- **Positif**: Konsisten dengan pola ADR-0003 (background task startup).
- **Positif**: `FILE_TTL_HOURS` yang sudah ada akhirnya dipakai.
- **Negatif**: Cleanup task membebani process task-tools (DB query periodik + I/O hapus).
  Untuk skala kecil-sedang dapat diabaikan.
- **Negatif**: Cleanup bersifat best-effort. Kalau task crash, file tidak terhapus sampai
  restart. Mitigasi: log error + lanjut (sama pola stale reclaimer).
- **Negatif**: File yang sudah dihapus tidak bisa di-recover. TTL 24 jam memberi window
  yang cukup untuk download ulang.

## Open questions

1. Apakah cleanup perlu juga menghapus `activity_logs` yang mereferensikan job dihapus?
   Rekomendasi: **tidak** — log adalah history, retain untuk audit.
2. Apakah perlu admin endpoint `/api/v1/admin/cleanup` untuk manual trigger?
   Rekomendasi: **tambah di follow-up** kalau butuh, MVP cukup periodic task.
3. TTL draft 1 jam cukup, atau perlu configurable lebih lama (mis. user upload lalu
   mikir lama sebelum confirm)? Rekomendasi: **1 jam** untuk MVP, naikkan kalau ada feedback.

## Referensi

- ADR-0003: pola background task startup (stale reclaimer)
- `src/config/env.rs:45-46` — `file_ttl_hours` (sudah ada, belum dipakai)
- `src/domain/storage.rs:75` — `delete_job_files(user_id, job_id)`
- `migrations/20260531070019_create_conversion_jobs.sql` — kolom `updated_at`, `status`
