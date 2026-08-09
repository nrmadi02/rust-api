# Blueprint Integrasi: TaskDesk (Better Auth) → task-tools (Rust/Axum)

> **Status**: Spesifikasi / blueprint untuk review — **belum diimplementasi**.
> **Tanggal**: 2026-08-08.
> **Tujuan**: task-tools di-consume oleh frontend TaskDesk, dengan autentikasi memakai
> identitas dari TaskDesk (Better Auth) lewat **shared-secret JWT HS256**.

---

## 1. Ringkasan keputusan

| Keputusan | Pilihan |
|---|---|
| Pola integrasi auth | **Shared secret HS256** — TaskDesk menerbitkan JWT, task-tools memverifikasi |
| Penanganan identitas | **Pakai `user_id` TaskDesk langsung** — task-tools tidak punya `users` table sendiri |
| Strategi ID mismatch | **Ubah task-tools ke `TEXT`** — `user.id` TaskDesk = 32-char alphanumeric, bukan UUID |
| Secret | `JWT_SECRET` task-tools = `BETTER_AUTH_SECRET` TaskDesk (string identik) |
| Transport token | `Authorization: Bearer <jwt>` dari frontend TaskDesk → task-tools |

### Mengapa shared-secret HS256 feasible

Better Auth sendiri memakai `BETTER_AUTH_SECRET` untuk HS256 JWT signing internal
(`node_modules/better-auth/dist/crypto/jwt.mjs:5-7`). Library menandatangani JWT dengan
`alg: "HS256"` dan key = `new TextEncoder().encode(secret)` (raw bytes dari string secret,
**tanpa key derivation** untuk path plain-JWT). Sehingga `jsonwebtoken` Rust dengan secret
string yang identik akan memverifikasi token yang diterbitkan TaskDesk tanpa derivasi tambahan.

---

## 2. Arsitektur alur

```
┌─────────────┐   1. login (email+pw)      ┌──────────────┐
│  Browser /  │ ─────────────────────────▶ │   TaskDesk   │
│   Frontend  │ ◀───────────────────────── │  (Better Auth│
│  TaskDesk   │   2. session cookie         │  cookie session)
│             │                             └──────────────┘
│             │   3. GET /api/v1/auth/token (with cookie)
│             │ ─────────────────────────▶ ┌──────────────┐
│             │ ◀───────────────────────── │   TaskDesk   │
│             │   4. { token: "<HS256>" }  │  sign JWT    │
│             │                             │  (BETTER_AUTH_SECRET)
│             │   5. POST /api/v1/convert/... Authorization: Bearer <jwt>
│             │ ─────────────────────────▶ ┌──────────────┐
│             │                             │  task-tools  │
│             │ ◀───────────────────────── │ verify JWT   │
│             │   6. conversion result     │ (JWT_SECRET ==│
│             │                             │  BETTER_AUTH_SECRET)
└─────────────┘                             └──────────────┘
```

**Token flow**:
1. User login ke TaskDesk → dapat session cookie (opaque, 7 hari).
2. Frontend call `GET /api/v1/auth/token` (cookie otomatis terkirim).
3. TaskDesk verifikasi session, lalu **sign JWT HS256** dengan `BETTER_AUTH_SECRET`.
4. Frontend terima `{ token }`, simpan di memory (atau sessionStorage — lihat §9 security).
5. Frontend kirim token sebagai `Authorization: Bearer <jwt>` ke setiap call task-tools.
6. task-tools verifikasi signature + claims via `JwtService::verify`.

---

## 3. Kontrak JWT (HARUS sama di kedua sisi)

| Claim | Tipe | Wajib | Sumber | Catatan |
|---|---|---|---|---|
| `sub` | string | ✅ | `session.user.id` (32-char) | JANGAN diparse sebagai UUID di task-tools |
| `email` | string | ✅ | `session.user.email` | |
| `iat` | integer (unix s) | ✅ | `now()` | Saat sign |
| `exp` | integer (unix s) | ✅ | `now() + TTL` | Default 3600s (1 jam) |
| `role` | string | opsional | `normalizeRole(user.role)` | Untuk gate future |
| Header `alg` | "HS256" | ✅ | hardcoded | Bukan RS256 |
| Header `typ` | "JWT" | ✅ | default | |

**TTL token**: usulkan 1 jam (3600s). Frontend minta ulang saat hampir expired
(auto-refresh). Berbeda dengan session TaskDesk (7 hari) — token task-tools short-lived
adalah praktik yang aman.

---

## 4. Scope perubahan

### 4.1 Sisi TaskDesk (TypeScript) — 2 file baru + 1 edit

| File | Aksi | Isi |
|---|---|---|
| `src/routes/api/v1/auth/token.ts` | **BARU** | Endpoint `GET /api/v1/auth/token` |
| `src/lib/server/auth/issue-task-tools-token.ts` | **BARU** (opsional, boleh inline) | Helper sign JWT |
| `src/env.ts` | edit | Tambah `TASK_TOOLS_JWT_TTL_SECONDS` (optional, default 3600) |

### 4.2 Sisi task-tools (Rust) — refaktor besar + migration

**Estimasi: ~17 source files + 3 test files + 1 migration + Cargo.toml.**

Detail tiap file di §6.

---

## 5. Detail implementasi sisi TaskDesk

### 5.1 `src/routes/api/v1/auth/token.ts` (BARU)

Endpoint penerbit token. Pakai pola yang sudah ada di `member-invite-requests.ts`
(createFileRoute + `server.handlers`), tapi auth via cookie session, bukan API key.

```ts
/**
 * GET /api/v1/auth/token — Issue a short-lived JWT for task-tools (shared-secret HS256).
 *
 * Auth: cookie session (Better Auth). Token ditandatangani dengan BETTER_AUTH_SECRET
 * (shared dengan JWT_SECRET task-tools).
 */
import { createFileRoute } from "@tanstack/react-router";
import { SignJWT } from "jose"; // tambahkan dependency: pnpm add jose

import { env } from "#/env";
import { auth } from "#/lib/auth";
import { normalizeRole } from "#/lib/permissions";

const TOKEN_TTL_SECONDS = 3600; // 1 jam

export const Route = createFileRoute("/api/v1/auth/token")({
  server: {
    handlers: {
      GET: async ({ request }) => {
        // 1. Verifikasi session cookie
        const session = await auth.api.getSession({ headers: request.headers });
        if (!session?.user) {
          return Response.json(
            { error: { code: "unauthorized", message: "Not authenticated" } },
            { status: 401 },
          );
        }

        // 2. Sign JWT HS256 dengan BETTER_AUTH_SECRET
        const secret = new TextEncoder().encode(env.BETTER_AUTH_SECRET);
        const now = Math.floor(Date.now() / 1000);
        const token = await new SignJWT({})
          .setProtectedHeader({ alg: "HS256", typ: "JWT" })
          .setSubject(session.user.id)          // sub = 32-char user.id
          .setIssuedAt(now)                     // iat
          .setExpirationTime(now + TOKEN_TTL_SECONDS) // exp
          .set("email", session.user.email)     // custom claim
          .set("role", normalizeRole((session.user as { role?: string | null }).role))
          .sign(secret);

        return Response.json(
          {
            data: { token, expiresIn: TOKEN_TTL_SECONDS },
          },
          { status: 200 },
        );
      },
    },
  },
});
```

**Catatan penting**:
- Pakai `jose` (bukan `jsonwebtoken`) — lebih modern, isomorphic, dan kompatibel dengan
  edge/Nitro. Tambah dependency: `pnpm add jose`.
- `setSubject` → claim `sub`. `set("email", ...)` → custom claim `email`.
- **Verifikasi compat**: task-tools pakai crate `jsonwebtoken 10.4.0` dengan default
  `Validation` yang memvalidasi `exp` dan alg `HS256`. Claims `sub`/`email`/`iat`/`exp`
  persis match. ✅

### 5.2 Pertanyaan environment variabel

`BETTER_AUTH_SECRET` sudah ada di `src/env.ts:9`. Tidak perlu secret baru — secret yang
sama dipakai task-tools sebagai `JWT_SECRET`. Pastikan **nilai string identik** di kedua
`.env`.

### 5.3 Frontend glue (TaskDesk)

Di tempat frontend pertama kali butuh akses task-tools (mis. saat user buka halaman
konversi), fetch token:

```ts
async function getTaskToolsToken(): Promise<string> {
  const res = await fetch("/api/v1/auth/token", { credentials: "include" });
  if (!res.ok) throw new Error("Not authenticated");
  const json = await res.json();
  return json.data.token;
}
```

Simpan di memory (React state/context) atau sessionStorage. **Hindari localStorage**
kecuali ada justifikasi (lihat §9). Setiap request ke task-tools:
`Authorization: Bearer ${token}`.

---

## 6. Detail implementasi sisi task-tools (Rust)

### 6.1 Strategi refaktor: `user_id: Uuid` → `String`

**Aturan transformasi**:
- `user_id: Uuid` → `user_id: String` (di struct field, fn signature, repository).
- `Uuid::parse_str(&claims.sub)` → `claims.sub.clone()` (di extractor).
- `user_id.to_string()` (path building) → `user_id` (sudah String).
- `job_id`, `ActivityLog.id`, `ConversionJob.id` **tetap Uuid** (identitas job, bukan user).
- `users.id` PK, `approved_by`, `rejected_by` → `TEXT` (ikut identitas user jadi String).

**Keputusan desain kritis** (must decide before coding):
- **`ActivityLog.resource_id`**: saat ini `Option<Uuid>`. `ActivityLog::login`/`logout`
  (`src/domain/activity_log.rs:361,374`) mengisi `Some(user_id)` ke resource_id. Kalau
  user_id jadi String, dua constructor ini break. **Rekomendasi**: ubah `resource_id`
  jadi `Option<String>`, dan resource_id menyimpan ID generik (job_id bisa `.to_string()`,
  user_id langsung String). Ini merapikan tipe dan menghindari konversi error-prone.
- **`User` entity**: pilihan "pakai user_id langsung tanpa users table" berarti `User`
  entity, `UserRepository`, `AuthService.register/login` jadi **dead code**. Pilihan:
  (a) hapus total, (b) biarkan tapi disable route register/login. **Rekomendasi (MVP)**:
  disable route dulu (§6.5), hapus di follow-up cleanup untuk minimize risiko.

### 6.2 File-by-file

#### `Cargo.toml`
- Tambah `tower-http = { version = "0.6", features = ["cors"] }` (untuk CORS, §6.6).
- Pertahankan `uuid`, `jsonwebtoken`, `chrono`, `sqlx` — masih dipakai untuk job_id.

#### `migrations/20260808000000_user_id_to_text.sql` (BARU)

```sql
-- Ubah user identity dari UUID ke TEXT untuk kompatibilitas dengan TaskDesk user.id
-- (32-char alphanumeric string dari Better Auth).

-- 1. Drop FK constraints dulu (tidak bisa alter kolom PK/FK secara langsung)
ALTER TABLE conversion_jobs DROP CONSTRAINT conversion_jobs_user_id_fkey;
ALTER TABLE activity_logs DROP CONSTRAINT activity_logs_user_id_fkey;

-- 2. users.id: PK UUID → TEXT
ALTER TABLE users DROP CONSTRAINT users_id_pk;  -- nama constraint mungkin beda, verifikasi
ALTER TABLE users ALTER COLUMN id TYPE TEXT;
ALTER TABLE users ALTER COLUMN id DROP DEFAULT;  -- hapus gen_random_uuid()
ALTER TABLE users ADD CONSTRAINT users_id_pk PRIMARY KEY (id);

-- 3. approved_by / rejected_by (UUID FK → TEXT FK)
ALTER TABLE users ALTER COLUMN approved_by TYPE TEXT;
ALTER TABLE users ALTER COLUMN rejected_by TYPE TEXT;

-- 4. conversion_jobs.user_id → TEXT, re-add FK
ALTER TABLE conversion_jobs ALTER COLUMN user_id TYPE TEXT;
ALTER TABLE conversion_jobs
  ADD CONSTRAINT conversion_jobs_user_id_fkey
  FOREIGN KEY (user_id) REFERENCES users(id);

-- 5. activity_logs.user_id → TEXT, re-add FK
ALTER TABLE activity_logs ALTER COLUMN user_id TYPE TEXT;
ALTER TABLE activity_logs
  ADD CONSTRAINT activity_logs_user_id_fkey
  FOREIGN KEY (user_id) REFERENCES users(id);
```

> ⚠️ **Verifikasi nama constraint** sebelum apply — jalankan `\d users` di psql untuk
> lihat nama constraint eksak. UUID→TEXT adalah implicit cast di Postgres (safe).
>
> ⚠️ **Karena pilihan "tanpa users table"**, pertimbangkan juga **drop FK total** dan
> bahkan drop tabel `users`. Tapi untuk MVP integrasi, pertahankan FK agar data lokal
> existing (kalau ada) tidak orphan. FK bisa di-drop nanti saat tabel users benar-benar
> dihapus.

#### `src/application/jwt.rs`
- L30: `generate(&self, user_id: Uuid, ...)` → `generate(&self, user_id: String, ...)`.
- L35: `sub: user_id.to_string()` → `sub: user_id`.
- `Claims.sub` sudah `String` (L8) — tidak berubah.

#### `src/presentation/middleware/auth.rs`
- L16: `pub user_id: uuid::Uuid` → `pub user_id: String` (di `AuthUser`).
- L21: sama untuk `ApprovedUser`.
- L44: `let user_id = uuid::Uuid::parse_str(&claims.sub).map_err(...)?` → `let user_id = claims.sub;`.

#### `src/domain/conversion_job.rs`
- L120: `pub user_id: Uuid` → `pub user_id: String`.
- L132, L148: constructor `new`/`new_with_id` param `user_id: Uuid` → `String`.
- L206-225 `ConversionJobRepository`:
  - L211 `find_by_user(... user_id: Uuid ...)` → `String`.
  - `find_by_id`, `update_status`, `delete_draft` (job_id) **tetap Uuid**.

#### `src/domain/activity_log.rs`
- L31: `pub user_id: Uuid` → `String`.
- L34: `pub resource_id: Option<Uuid>` → `Option<String>` (keputusan §6.1).
- L43, L77, L98, ... (semua constructor): `user_id: Uuid` → `String`.
- L361, L374 (`login`/`logout`): `Some(user_id)` ke `resource_id` sekarang type-match (String).
- L386 `find_by_user`: `user_id: Uuid` → `String`.

#### `src/domain/user.rs`
- L18: `pub id: Uuid` → `pub id: String` (identitas user).
- L23, L25: `approved_by: Option<Uuid>` / `rejected_by: Option<Uuid>` → `Option<String>`.
- L36, L38: trait method `get_status`, `find_by_id`: `Uuid` → `String`.

#### `src/domain/storage.rs`
- Semua method dengan `user_id: Uuid` (L24, L26, L27, L33, L42, L51, L66, L72) → `String`.
- `job_id: Uuid` **tetap**.

#### `src/infrastructure/conversion_job_repository.rs`
- L89: `user_id: Uuid` → `String`.
- L48, L117, L132: bind `user_id` — `sqlx::query_as!` akan type-infer dari kolom TEXT.
  Ganti `.bind(user_id)` jadi bind String (atau &user_id).
- Job id bindings (L143, L184) tetap Uuid.

#### `src/infrastructure/activity_log_repository.rs`
- L53: `user_id: Uuid` → `String`.
- L37, L79, L94: bind user_id → String.
- L65, L74, L91: kolom `user_id`, `resource_id` di SELECT → map ke String field.

#### `src/infrastructure/user_repository.rs`
- L49: `find_by_id(&self, id: Uuid)` → `String`.
- L107: `get_status(&self, user_id: Uuid)` → `String`.
- L31, L59: `approved_by`, `rejected_by` → String.

#### `src/infrastructure/local_storage_repository.rs`
- Semua `user_id: Uuid` (L31, L37, L42, L46, L51, L55, L111, L119, L123, L139, L155, L168,
  L191, L216) → `String`.
- L33: `.join(user_id.to_string())` → `.join(&user_id)`.
- L112, L120, L124: `format!("uploads/{}/{}/...", user_id, ...)` — tetap valid (String Display).
- `job_id` tetap Uuid.

#### `src/application/conversion.rs`
- Semua method `upload_*`/`compress_*`/`merge_*`/`extract_*`/`split_*` (L135-759):
  `user_id: Uuid` → `String` di parameter.
- `list_my_conversion_jobs` (L852), `get_conversion_job_status` (L870), `delete_draft_job`
  (L888), `enqueue_conversion_job` (L918), `download_converted_file` (L962),
  `download_page` (L1023): `user_id: Uuid` → `String`.
- L879, L897, L927, L971: ownership check `job.user_id != user_id` — tetap valid (String == String).
- Result struct `job_id: Uuid` (L42, L51, L61, L71) **tetap Uuid**.

#### `src/application/auth.rs`
- L14: `pub id: Uuid` → `String` (`UserProfile.id`).
- L18, L20: `approved_by`/`rejected_by` → `Option<String>`.
- L132, L134, L142, L144: method signatures `Uuid` → `String`.
- L82, L122: `jwt_service.generate(user.id, ...)` — `user.id` sekarang String, match.

#### `src/application/activity_log.rs`
- L19: `user_id: Uuid` → `String`.

#### `src/presentation/dto/auth.rs`
- L39: `pub id: uuid::Uuid` → `String`.
- L43, L45: `approved_by`/`rejected_by` → `Option<String>`.
- L50-64 `From<UserProfile>`: map field.
- Test L81-126: ganti `Uuid::parse_str(...)` jadi string literal.

#### `src/presentation/dto/conversion.rs`
- Tidak ada `user_id` field. `job_id`/`id` tetap Uuid. **Tidak berubah.**

#### `src/presentation/dto/activity_log.rs`
- L20: `pub resource_id: Option<uuid::Uuid>` → `Option<String>`.
- L17: `pub id: uuid::Uuid` (activity log id) **tetap Uuid**.
- `From<ActivityLog>`: map field.

#### `src/presentation/handlers/conversion.rs`
- Handler signature pakai `auth.user_id` (sudah String setelah extractor diubah).
- L325, L337, L359, ... `#[utoipa::path]` params `Path<Uuid>` (job id) **tetap Uuid**.
- Tidak ada `Uuid` annotation untuk user_id di handler.

#### `src/presentation/handlers/auth.rs`
- Registration/login flows. `UserProfile.id` jadi String.
- **Disable** endpoint ini (§6.5) — comment out route atau return 410 Gone.

#### `src/presentation/handlers/profile.rs`
- L27: `get_current_user(auth.user_id)` — `auth.user_id` sudah String.

#### `src/presentation/handlers/activity_log.rs`
- L36: `list_my_activity_logs(auth.user_id, ...)` — sudah String.

#### `src/presentation/router.rs` — disable auth lokal + CORS (§6.5, §6.6)

#### `src/lib.rs`
- AppState field `auth_service` tetap (untuk `ApprovedUser`), tapi `AuthService.register`
  tidak dipanggil lagi. Bisa jadi stub.

### 6.5 Disable endpoint auth lokal

Di `src/presentation/router.rs`, hapus (atau comment) `auth_routes`:
```rust
// Disabled — auth delegated to TaskDesk (Better Auth)
// let auth_routes = Router::new()
//     .route("/api/auth/register", post(auth::register))
//     .route("/api/auth/login", post(auth::login))
//     .layer(GovernorLayer::new(login_governer_config));
```
Dan hapus `.merge(auth_routes)` dari `public` (L37). `register`/`login` handler code bisa
dibiarkan (dead code) atau dihapus di follow-up.

### 6.6 CORS

Tambah layer CORS di `src/presentation/router.rs`:
```rust
use tower_http::cors::{Any, CorsLayer};
// ...
let cors = CorsLayer::new()
    .allow_origin(env frontend TaskDesk)  // mis. "http://localhost:3000" di dev
    .allow_methods([Method::GET, Method::POST, Method::DELETE])
    .allow_headers([AUTHORIZATION, CONTENT_TYPE]);
Router::new().merge(public).merge(protected).merge(doc).layer(cors)
```
Tambah env `CORS_ALLOWED_ORIGINS` di `src/config/env.rs`.

> ⚠️ Untuk production, **jangan pakai `Any`** — whitelist origin TaskDesk spesifik.

### 6.7 `profile/me` handler — baca dari claims, bukan DB

Saat ini `profile::me` (`src/presentation/handlers/profile.rs`) query DB via
`auth_service.get_current_user(auth.user_id)`. Kalau task-tools tidak punya users table
yang reliable, ini harus **baca dari JWT claims** saja:
```rust
pub async fn me(auth: AuthUser, ...) -> ... {
    // Langsung dari token, tanpa DB lookup
    Json(UserResponse { id: auth.user_id, email: auth.email, ... })
}
```

### 6.8 Tests

#### `tests/conversion_use_cases.rs`
- Ganti semua `let user_id = Uuid::new_v4();` → `let user_id = TEST_USER_ID.to_string();`
  (konstanta 32-char string di top of file).
- L315: `.join(user_id.to_string())` → `.join(&user_id)`.
- Ownership assertion (L578, L610, ...) `assert_eq!(result.job.user_id, user_id)` tetap valid.

#### `tests/support/app.rs`
- L40: `pub user_id: Uuid` → `pub user_id: String`.
- L87: `jwt_service.generate(user.id, ...)` — `user.id` String.
- L136: `user_id: user.id` — String.

#### `tests/support/mocks.rs`
- L72, L155: `find_by_user` signature `user_id: Uuid` → `String`.
- L83: `.filter(|job| job.user_id == user_id)` — valid (String == String).
- MockStorage (L365-513): semua `user_id: Uuid` → `String`.
- L367, L410, L435: `format!` dengan user_id — valid.
- L505: `.join(user_id.to_string())` → `.join(&user_id)`.

#### `tests/api_integration.rs`
- Job id `parse::<Uuid>()` (L213, L323, ...) **tetap Uuid**.
- `TestApp.user_id` mengikuti tipe baru (String).

---

## 7. Urutan implementasi (build sequence)

Dipecah agar kompilabel di tiap milestone (compile-check antar langkah):

### Milestone A — Foundation (Rust)
1. **Migration** `20260808000000_user_id_to_text.sql` — verifikasi constraint name dulu.
2. **`Cargo.toml`** — tambah `tower-http`.
3. Refaktor **domain layer**: `conversion_job.rs`, `activity_log.rs`, `user.rs`, `storage.rs`.
4. Refaktor **infrastructure layer**: 4 repo files + `local_storage_repository.rs`.
5. Refaktor **application layer**: `conversion.rs`, `auth.rs`, `activity_log.rs`, `jwt.rs`.
6. Refaktor **presentation**: `middleware/auth.rs`, `dto/auth.rs`, `dto/activity_log.rs`.
7. Refaktor **tests**: `conversion_use_cases.rs`, `support/app.rs`, `support/mocks.rs`.
8. `cargo build` + `cargo test` — harus semua pass.

### Milestone B — Integration plumbing (Rust)
9. **Disable** auth route lokal (`router.rs`).
10. **CORS layer** (`router.rs` + env `CORS_ALLOWED_ORIGINS`).
11. **`profile/me`** baca dari claims.
12. Set `.env`: `JWT_SECRET=<sama dengan BETTER_AUTH_SECRET TaskDesk>`.
13. `cargo test` lagi — full pass.

### Milestone C — Token issuer (TaskDesk)
14. `pnpm add jose` di TaskDesk.
15. Buat `src/routes/api/v1/auth/token.ts`.
16. (Opsional) tambah `TASK_TOOLS_JWT_TTL_SECONDS` env.

### Milestone D — End-to-end test
17. Jalankan TaskDesk + task-tools + DB.
18. Login TaskDesk → fetch `/api/v1/auth/token` → dapat JWT.
19. Decode JWT (jwt.io) → verifikasi claims `sub`/`email`/`exp` benar.
20. Call task-tools `POST /api/v1/convert/pdf-to-word` dengan `Authorization: Bearer <jwt>`.
21. Verifikasi job created dengan `user_id` = `sub` TaskDesk.
22. Test ownership: user A tidak bisa GET job user B.
23. Test expired token → 401.
24. Test token dari secret beda → 401.

---

## 8. Risiko & mitigasi

| Risiko | Mitigasi |
|---|---|
| Constraint FK punya nama beda → migration gagal | Query `\d <table>` dulu, sesuaikan nama |
| Lupa satu `Uuid` binding → compile error cascade | Build bertahap per layer (Milestone A) |
| `ActivityLog.resource_id` tipe ambigu | Putuskan §6.1 di awal; rekomendasi `Option<String>` |
| Token leak via XSS | Token di memory/sessionStorage, bukan localStorage; short TTL 1 jam |
| `BETTER_AUTH_SECRET` beda nilai antar env | Document; verify via base64 decode di kedua sisi |
| Data existing di `users` table jadi orphan | Untuk MVP, retain FK + users table; drop nanti |
| CORS block di browser | Test dengan origin spesifik; jangan `Any` di prod |
| Enforcement auth per-handler (bukan layer) | Risks tetap ada; rekomendasi follow-up ke layer middleware |

---

## 9. Catatan keamanan

- **Token storage**: simpan di memory (React state/context) — paling aman. sessionStorage
  acceptable untuk MVP (cleared saat tab tutup). **Hindari localStorage** rentan XSS.
- **TTL pendek**: token task-tools 1 jam, bukan 7 hari (session TaskDesk). Frontend
  auto-refresh saat hampir expired.
- **Shared secret management**: `BETTER_AUTH_SECRET` = `JWT_SECRET` — jangan commit ke git.
  Pakai secret manager di prod (Coolify env, Vault, dll).
- **Rotasi secret**: kalau secret berubah, semua token outstanding invalid. Karena TTL
  pendek (1 jam), dampak rotasi minimal.
- **Network isolation**: task-tools sebaiknya tidak expose ke internet langsung. Letakkan
  di belakang TaskDesk atau di private network (Docker internal).

---

## 10. Open questions (perlu keputusan sebelum coding)

1. **`ActivityLog.resource_id`**: `Option<Uuid>` → `Option<String>`? (Rekomendasi: ya)
2. **`User` entity & `users` table**: hapus total, atau retain sebagai vestigial untuk MVP?
   (Rekomendasi: retain, disable route, hapus di follow-up)
3. **Token storage frontend**: memory vs sessionStorage? (Rekomendasi: memory untuk MVP)
4. **`role` claim**: dikirim di JWT? Dipakai untuk gate apa di task-tools? (Rekomendasi:
   kirim, tapi belum dipakai untuk gate di MVP — siap untuk future)
5. **Audience/issuer claims** (`iss`/`aud`): ditambahkan untuk verifikasi stricter?
   (Rekomendasi: opsional di MVP, recommended untuk prod)

---

## 11. Referensi

### task-tools (Rust)
- `src/application/jwt.rs` — `Claims { sub, email, exp, iat }`, HS256.
- `src/presentation/middleware/auth.rs` — `AuthUser` extractor, parse sub sebagai Uuid (akan diubah).
- `src/config/env.rs` — `JWT_SECRET`, `JWT_EXPIRES_IN`.
- `src/presentation/router.rs` — router, no CORS, auth_routes akan di-disable.

### TaskDesk (TypeScript)
- `src/lib/auth.ts` — Better Auth instance, plugin organization + admin.
- `src/lib/server/auth/auth.ts` — `requireAuth()`, `AuthUser`.
- `src/env.ts` — `BETTER_AUTH_SECRET`, `MEMBER_INVITE_REQUEST_API_KEY`.
- `src/routes/api/v1/member-invite-requests.ts` — pattern API route dengan auth sendiri.
- `src/db/schemas/auth-schema.ts` — `user.id` = text (32-char random string).
- `node_modules/better-auth/dist/crypto/jwt.mjs` — `signJWT` HS256 dengan raw secret bytes.
