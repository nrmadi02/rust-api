# 0002. Strategi Database: PostgreSQL Sendiri via Docker Compose

- Status: accepted
- Date: 2026-08-08

## Context

task-tools akan di-deploy di Coolify, terpisah dari TaskDesk (lihat ADR-0001 untuk
konteks integrasi auth). Ada pertanyaan strategis tentang bagaimana database task-tools
disediakan dan apakah perlu berbagi infrastruktur DB dengan TaskDesk.

### Opsi yang dipertimbangkan

**A. DB instance sendiri via docker-compose (standalone)** — task-tools punya PostgreSQL
server sendiri, diprovision lewat docker-compose di project task-tools. Tidak ada
interaksi DB dengan TaskDesk.

**B. Share instance Postgres, beda database** — satu PostgreSQL server dipakai dua-duanya,
tapi `CREATE DATABASE task_tools;` terpisah dari `taskdesk`. Logical separation.

**C. Share database + schema sama (tergabung)** — task-tools pakai database yang sama
dengan TaskDesk, tabel dicampur di schema `public`, FK `conversion_jobs.user_id` bisa
mengacu langsung ke tabel `user` Better Auth.

## Decision

Adopsi **opsi A**: task-tools memakai **PostgreSQL sendiri yang diprovision via
docker-compose** di project task-tools. Tidak berbagi infrastruktur DB dengan TaskDesk.

### Implikasi

1. **Isolasi penuh** — task-tools punya tabel sendiri (`conversion_jobs`, `activity_logs`,
   `users`/sebagaimana direfaktor di ADR-0001). TaskDesk punya tabel Better Auth-nya.
   Tidak ada FK lintas service, tidak ada interaksi DB.

2. **`DATABASE_URL`** task-tools menunjuk ke Postgres-nya sendiri, didefinisikan di
   `.env` dan `docker-compose.yml` task-tools. Connection string tidak berkaitan dengan
   TaskDesk.

3. **Konsisten dengan ADR-0001** — integrasi auth murni lewat JWT shared-secret stateless.
   task-tools tidak pernah membaca DB TaskDesk untuk verifikasi token (verifikasi
   dilakukan dengan `JWT_SECRET` = `BETTER_AUTH_SECRET`). Skema DB terpisah = konsisten
   dengan arsitektur service-oriented yang decoupled.

4. **Migrations** task-tools berjalan di DB-nya sendiri — tidak ada risiko bentrok dengan
   migration Better Auth TaskDesk.

5. **docker-compose.yml** perlu dibuat (atau dilengkapi) untuk menyediakan service
   PostgreSQL (+ optionally Redis untuk masa depan, walau ADR-0003 memakai Postgres queue).
   Termasuk volume persistence, healthcheck, dan network internal.

## Consequences

- **Positif**: Isolasi total — failure/backup/migration satu service tidak mempengaruhi
  yang lain. task-tools bisa di-develop dan di-test tanpa TaskDesk running.
- **Positif**: Tidak ada lock-in ke internal schema Better Auth. Kalau Better Auth upgrade
  dan ubah struktur tabel, task-tools tidak terdampak.
- **Positif**: Sesuai pola microservice — setiap service punya datastore sendiri,
  komunikasi lewat kontrak (JWT/API), bukan shared DB.
- **Negatif**: Dua PostgreSQL server untuk di-manage di Coolify (resource, backup,
  monitoring masing-masing). Untuk skala kecil-sedang ini acceptable.
- **Negatif**: Tidak ada referential integrity lintas service (FK `user_id` task-tools
  tidak bisa menjamin user ada di TaskDesk). Dimitigasi: task-tools mempercayai token yang
  sudah diverifikasi signature-nya (jika token valid, `sub` pasti user TaskDesk yang sah).

## Referensi

- ADR-0001: Integrasi Autentikasi dengan TaskDesk via Shared-Secret JWT HS256
- `migrations/` — schema task-tools saat ini
- `src/lib.rs` — `PgPool::connect(&config.database_url)`
