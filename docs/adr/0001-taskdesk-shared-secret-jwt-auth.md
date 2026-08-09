# 0001. Integrasi Autentikasi dengan TaskDesk via Shared-Secret JWT HS256

- Status: proposed
- Date: 2026-08-08

## Context

task-tools adalah service konversi/processing file (Rust/Axum) yang saat ini memiliki
sistem autentikasi mandiri: register/login lokal, tabel `users` sendiri, dan JWT HS256
dengan `user_id` bertipe `Uuid`. Service ini akan dikonsumsi oleh frontend aplikasi
TaskDesk (TanStack Start + Better Auth + Drizzle).

TaskDesk adalah sumber kebenaran identitas user: login, session, dan role dikelola oleh
Better Auth (session cookie opaque, bukan JWT). Saat ini TaskDesk **belum pernah**
menerbitkan JWT — autentikasi seluruhnya berbasis cookie session.

Ada dua permasalahan yang harus dijembatani:

1. **Transport token**: task-tools memverifikasi `Authorization: Bearer <jwt>`,
   sedangkan TaskDesk berbasis cookie session. Frontend tidak bisa meneruskan cookie
   TaskDesk ke service Rust yang berbeda origin.
2. **Mismatch format ID**: `user.id` TaskDesk adalah string alphanumeric 32-char (output
   `generateId()` Better Auth default), **bukan UUID**. Sementara extractor task-tools
   (`src/presentation/middleware/auth.rs`) memparse `claims.sub` sebagai `Uuid` lewat
   `Uuid::parse_str`. Token dengan `sub` non-UUID akan **selalu ditolak (401)**.

### Opsi yang dipertimbangkan

**A. Shared-secret HS256** — TaskDesk menerbitkan JWT dengan secret yang sama dipakai
task-tools untuk verifikasi. Minim ubahan di sisi verifikasi Rust.

**B. RS256 asymmetric** — TaskDesk sign dengan private key, task-tools verify dengan
public key. Tidak ada secret dibagi, tapi butuh ubah `JwtService` dari HS256 → RS256.

**C. Token introspection** — task-tools call balik endpoint TaskDesk untuk validasi
token tiap request (dengan cache). Paling decoupled, ada latency.

**D. Gateway/BFF** — backend TaskDesk jadi proxy ke task-tools; task-tools jadi
internal-only service.

## Decision

Adopsi **opsi A: shared-secret HS256** dengan strategi identitas **"pakai `user_id`
TaskDesk langsung"** (task-tools tidak memelihara tabel users sebagai sumber kebenaran).

### Konsekuensi teknis

1. **Secret**: `JWT_SECRET` task-tools diisi nilai string **identik** dengan
   `BETTER_AUTH_SECRET` TaskDesk. Feasible karena Better Auth sendiri memakai secret
   tersebut untuk HS256 dengan raw bytes (`node_modules/better-auth/dist/crypto/jwt.mjs:5-7`),
   tanpa key derivation pada path plain-JWT.

2. **Kontrak JWT**: `{ sub, email, iat, exp }` HS256, `sub` = `session.user.id` TaskDesk
   (string 32-char, **tidak diparse sebagai UUID**).

3. **Refaktor tipe `user_id`**: `Uuid` → `String` di seluruh layer task-tools (domain,
   infrastructure, application, presentation, tests). `job_id`, `ActivityLog.id`, dan
   `ConversionJob.id` **tetap Uuid** (identitas job, bukan user). Migration baru mengubah
   kolom `user_id` (dan `users.id`, `approved_by`, `rejected_by`) dari `UUID` → `TEXT`.

4. **Endpoint auth lokal di-disable**: `/api/auth/register` dan `/api/auth/login` dihapus
   dari router. TaskDesk menjadi satu-satunya sumber identitas.

5. **CORS**: tambah layer `tower-http::cors` (task-tools belum punya) — wajib karena
   frontend TaskDesk (beda origin/port) memanggil task-tools langsung.

6. **`profile/me`**: baca identitas dari JWT claims, bukan dari lookup tabel `users`.

### Detail implementasi lengkap

Lihat blueprint: [`docs/integration-taskdesk-auth.md`](../integration-taskdesk-auth.md).

## Consequences

- **Positif**: Minim ubahan algoritma kriptografi — `JwtService` Rust tetap HS256,
  verifikasi tetap pakai `jsonwebtoken` dengan default validation.
- **Positif**: Identitas user tunggal di TaskDesk; tidak ada sinkronisasi users table
  antar service.
- **Positif**: Token short-lived (1 jam) lebih aman daripada mempercayakan session cookie
  7-hari ke service eksternal.
- **Negatif**: Dua service berbagi satu secret. Manajemen secret harus disiplin (env var,
  secret manager di prod). Rotasi secret meng-invalidasi semua token outstanding — dampak
  minimal karena TTL pendek.
- **Negatif**: Refaktor `Uuid` → `String` menyentuh ~17 source files + 3 test files +
  migration. Risiko compile-error cascade kalau satu binding terlewat — dimitigasi dengan
  build bertahap per layer.
- **Negatif**: Tabel `users` task-tools jadi vestigial. Untuk MVP constraint FK tetap
  dipertahankan agar data existing tidak orphan; penghapusan total ditunda ke follow-up.
- **Risiko tertahan**: Enforcement auth task-tools masih per-handler (extractor
  `AuthUser`), bukan layer middleware di router. Handler yang lupa pasang param `AuthUser`
  diam-diam menjadi publik. Direkomendasikan follow-up konversi ke layer middleware.

## Open questions (belum diputuskan saat ADR ini ditulis)

1. `ActivityLog.resource_id` (`Option<Uuid>`) ikut menjadi `Option<String>`? Rekomendasi: ya.
2. Tabel `users` dihapus total atau retain sebagai vestigial untuk MVP? Rekomendasi: retain.
3. Token storage frontend: memory vs sessionStorage? Rekomendasi: memory untuk MVP.
4. Claim `role` dikirim dan dipakai untuk gate apa? Rekomendasi: kirim, belum dipakai di MVP.
5. Klaim `iss`/`aud` ditambahkan untuk verifikasi stricter? Rekomendasi: opsional di MVP.

## Referensi

- Blueprint: [`docs/integration-taskdesk-auth.md`](../integration-taskdesk-auth.md)
- Sisi TaskDesk: `tanstack-start/adr/0008-issue-task-tools-jwt-from-taskdesk.md`
- task-tools `src/application/jwt.rs` — `Claims { sub, email, exp, iat }`, HS256
- task-tools `src/presentation/middleware/auth.rs` — extractor `AuthUser` (parse sub → Uuid, akan diubah)
- Better Auth HS256 internals: `better-auth/dist/crypto/jwt.mjs:5-7`
