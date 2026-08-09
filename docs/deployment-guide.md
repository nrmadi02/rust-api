# Deployment Guide — task-tools

> Panduan deployment Docker untuk Coolify (atau Docker host lain). Arsitektur
> memakai **compose** (multi-service sidecar pattern).

---

## Arsitektur

```
compose.yml
├── postgres      # PostgreSQL 16 (data: postgres_data volume)
├── unoserver     # LibreOffice headless daemon (sidecar, port 2003 internal)
└── app           # task-tools (Rust/Axum, port 3000 → expose 8888 ke host)
    └── storage   # local FS volume (app_storage) — atau pakai S3 (STORAGE_BACKEND=s3)
```

**Alur dependency**: `app` `depends_on` `postgres` (healthy) + `unoserver` (healthy).
Semua service di network `backend` (bridge). App expose ke host via `127.0.0.1:8888`
(default, bisa diubah `APP_BIND_ADDRESS`/`APP_PORT`) — Coolify reverse proxy forward
trafik ke sana.

### Kenapa unoserver sidecar (bukan in-app)?

- `unoserver` daemon butuh LibreOffice (~500MB) + punya lifecycle sendiri.
- Sidecar terpisah = isolasi crash, scaling independen, image app tetap kecil.
- `compose.yml:26-48` sudah set healthcheck TCP socket check (port 2003) +
  resource limit (1GB RAM, 1 CPU).

---

## Quick start (Coolify)

1. **Push repo** ke git, connect Coolify ke repo.
2. **Set build type**: Dockerfile, build context = root.
3. **Deploy via compose**: Coolify detect `compose.yml` otomatis. Set env vars
   (lihat `.env.example`):
   - `POSTGRES_PASSWORD` (required, no default)
   - `DATABASE_URL=postgres://task_tools:<password>@postgres:5432/task_tools`
   - `JWT_SECRET` (min 32 chars, required)
   - Untuk S3 (optional, recommended prod): `STORAGE_BACKEND=s3` + `S3_*` vars
4. **Coolify** akan: build image (Dockerfile), start postgres + unoserver + app,
   forward port.

### Local dev (tanpa Coolify)

```bash
cp .env.example .env
# edit .env: set POSTGRES_PASSWORD, DATABASE_URL, JWT_SECRET
docker compose up -d --build
curl http://localhost:8888/   # healthcheck
```

---

## Environment variables

Lihat `.env.example` untuk daftar lengkap. Yang wajib:

| Var | Contoh | Catatan |
|---|---|---|
| `POSTGRES_PASSWORD` | `strong-random` | Required, no default |
| `DATABASE_URL` | `postgres://task_tools:pw@postgres:5432/task_tools` | Hostname = service name `postgres` |
| `JWT_SECRET` | `openssl rand -hex 32` | Min 32 chars |

Opsional (sudah ada default di `compose.yml`):

| Var | Default | Catatan |
|---|---|---|
| `STORAGE_BACKEND` | `local` | `local` (volume) atau `s3` (RustFS/MinIO/AWS) |
| `APP_PORT` | `8888` | Host port mapping |
| `UNOSERVER_HOST` | `unoserver` | Service name, jangan `localhost` |
| `S3_*` | (kosong) | Wajib jika `STORAGE_BACKEND=s3` |

---

## ⚠️ Follow-up: SQLx offline cache (build reproducibility)

Saat ini Dockerfile builder butuh **live PostgreSQL** saat `cargo build` karena
`sqlx::query!` macro query DB saat compile untuk type-checking. Ini fragil:
- `service postgresql start` di Docker build (tidak ada systemd) bisa gagal di
  beberapa CI/CD runner.
- Build tidak reproducible dari source + lockfile saja.

**Solusi (TODO — butuh DB lokal sekali untuk generate cache):**

```bash
# 1. Jalankan lokal dengan DATABASE_URL live
export DATABASE_URL=postgres://task_tools:pw@localhost:5432/task_tools
sqlx database create
sqlx migrate run

# 2. Generate offline cache (.sqlx/ dir)
cargo sqlx prepare -- --features runtime-tokio,tls-native-tls,postgres,uuid,chrono

# 3. Commit .sqlx/ ke repo (jangan gitignore)
git add .sqlx/ && git commit -m "chore: add sqlx offline query cache"

# 4. Update Dockerfile builder: hapus postgresql deps + service start, set:
#    ENV SQLX_OFFLINE=true
#    RUN cargo build --release   (no DB needed)
```

Setelah ini, Dockerfile builder tidak butuh postgres sama sekali — build jadi
reproducible dan cepat. Dockerfile sudah ada comment `TODO(M2)` di lokasi yang
tepat sebagai panduan.

---

## Troubleshooting

### Container healthy tapi semua konversi Office gagal
- Cek `UNOSERVER_HOST` = service name (`unoserver`), bukan `localhost`/`127.0.0.1`.
- Cek unoserver container healthy (`docker compose ps`).
- Cek log app: `unoconvert failed, retrying once: ...`.

### Upload file hilang setelah container restart
- Local backend (`STORAGE_BACKEND=local`): pastikan volume `app_storage` mounted.
- Atau pakai S3 (`STORAGE_BACKEND=s3`) — file di object storage, tahan restart.

### Build lambat / cache miss
- Pastikan BuildKit enabled (`DOCKER_BUILDKIT=1` atau Docker 23+).
- Cache mount (`--mount=type=cache`) butuh BuildKit. Coolify pakai BuildKit by default.

---

## Referensi
- `Dockerfile` — multi-stage build (builder + runtime)
- `compose.yml` — orchestration (postgres + unoserver + app)
- `docker/unoserver/Dockerfile` — image sidecar unoserver
- `docker/entrypoint.sh` — run migration + exec app
- `.env.example` — template env vars
- ADR-0002 (DB standalone), ADR-0005 (S3/RustFS storage)
