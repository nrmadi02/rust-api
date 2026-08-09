# 0005. Storage Cloud: S3-Compatible (RustFS) dengan Hybrid Download

- Status: accepted
- Date: 2026-08-08

## Context

Storage saat ini adalah local filesystem (`LocalStorageRepository`,
`src/infrastructure/local_storage_repository.rs`). Ini cocok untuk dev tapi tidak untuk
production multi-instance: kalau task-tools di-scale ke beberapa pod, file yang di-upload
ke pod A tidak ada di pod B, dan download ke pod B gagal. Selain itu, local FS tidak punya
durability (hilang kalau pod restart tanpa persistent volume).

Abstraction `StorageRepository` trait (`src/domain/storage.rs`) sudah ada dan well-designed
— semua operasi storage (save/read/delete) lewat trait ini. Local adalah satu-satunya impl.
Menuju production perlu impl S3-compatible yang reusable.

### Pilihan storage backend

**A. RustFS** — S3-compatible object storage (yang sudah dipakai TaskDesk via
   `RUSTFS_*` env). Bisa share instance TaskDesk atau buat baru.
**B. MinIO sendiri** — instance sendiri di docker-compose task-tools.
**C. AWS S3 / cloud managed**.

### Pilihan model download

**A. Presigned URL redirect** — task-tools generate presigned URL S3 (TTL pendek), return
   ke client sebagai 302 redirect atau JSON field. Client download langsung dari S3.
   Bandwidth task-tools minim.
**B. Proxy stream** — task-tools tetap endpoint `/download`, stream bytes S3→client.
   Frontend tidak berubah, tapi bandwidth 2x (S3→task-tools→client).
**C. Hybrid** — default presigned URL, fallback proxy kalau S3 tidak reachable / untuk
   endpoint yang musti proxy (mis. page images via path).

## Decision

- **Backend: Opsi A — RustFS** (share dengan TaskDesk atau instance baru).
- **Model download: Opsi C — Hybrid** (presigned URL default + proxy fallback).

### Detail backend RustFS

1. **Trait-based**: tambah impl `S3StorageRepository` di
   `src/infrastructure/s3_storage_repository.rs` yang mengimplementasikan
   `StorageRepository` (trait sama dengan `LocalStorageRepository`). Semua consumer
   (conversion service, worker, handler) tidak berubah — hanya ganti impl di wiring
   (`lib.rs`).

2. **Dependency**: tambah `aws-sdk-s3` (atau `rust-s3` / `object_store`) ke Cargo.toml.
   Rekomendasi: `aws-sdk-s3` (most mature, supports presigning natively).

3. **Env config baru** (mirror TaskDesk `RUSTFS_*`):
   ```
   STORAGE_BACKEND=local|s3       # default local (dev), s3 untuk prod
   S3_ENDPOINT=https://...        # RustFS endpoint
   S3_REGION=us-east-1
   S3_ACCESS_KEY_ID=...
   S3_SECRET_ACCESS_KEY=...
   S3_BUCKET=task-tools-uploads
   S3_PUBLIC_URL=https://...      # opsional, untuk presigned URL public base
   ```

4. **Key mapping**: local path `uploads/{user_id}/{job_id}/input.pdf` → S3 object key
   `uploads/{user_id}/{job_id}/input.pdf` (sama, gunakan `/` separator). Output path
   `outputs/{job_id}/output.docx` → key sama. Tidak ada transformasi —
   `input_relative_path`/`output_relative_path` yang sudah ada langsung jadi S3 key.

5. **Bucket layout**: semua input+output+page images di satu bucket
   (`task-tools-uploads`). Prefix `uploads/` untuk input, `outputs/` untuk output.

### Detail hybrid download

1. **Presigned URL (default path)**:
   - Handler `download_job` (dan `download_job_page`) cek: kalau backend = S3, generate
     presigned GET URL (TTL mis. 5 menit), return **302 redirect** ke URL tersebut.
   - Client (browser) otomatis follow redirect, download langsung dari RustFS.
   - Bandwidth task-tools minim — hanya sign URL, tidak proxy bytes.
   - Ownership check tetap dilakukan SEBELUM sign URL (jangan sign URL untuk job orang lain).

2. **Proxy fallback**:
   - Kalau `STORAGE_BACKEND=local` (dev), tetap stream bytes dari local FS (behavior saat
     ini, tidak berubah).
   - Kalau S3 generate presigned URL gagal (RustFS unreachable, error sign), fallback ke
     proxy stream: fetch object dari S3 di server, stream ke client. Log warning.

3. **Response shape**:
   - S3 mode sukses: `302 Location: <presigned-url>` (client transparent download).
   - S3 mode fallback / local mode: `200` + body stream + `Content-Disposition: attachment`.
   - Frontend bisa handle keduanya (browser auto-follow 302).

4. **Page images** (`GET /jobs/{id}/pages/{page}`): presign per-page object key. Pola sama.

### Wiring di `lib.rs`

```rust
let storage: Arc<dyn StorageRepository> = match config.storage_backend.as_str() {
    "s3" => Arc::new(S3StorageRepository::new(...).await?),
    _ => Arc::new(LocalStorageRepository::new(&config.storage_base_path, config.max_upload_size_mb)),
};
```

`config.storage_backend` baru di `src/config/env.rs`.

## Consequences

- **Positif**: Production-ready, scalable. Bisa multi-instance tanpa shared FS.
- **Positif**: Durability via object storage (replication, versioning di RustFS).
- **Positif**: Presigned URL menghemat bandwidth task-tools — S3/RustFS langsung serve.
- **Positif**: Trait abstraction membayar utang — semua consumer tidak berubah, hanya wiring.
- **Positif**: Local mode tetap untuk dev (STORAGE_BACKEND=local), zero-config.
- **Negatif**: Dependency baru `aws-sdk-s3` (cukup besar, menambah binary size & build time).
- **Negatif**: Presigned URL TTL pendek (5 menit) — client harus download cepat setelah
  dapat URL, atau minta ulang. Mitigasi: TTL 5 menit cukup untuk sebagian besar case.
- **Negatif**: 302 redirect dari endpoint task-tools ke RustFS bisa bermasalah kalau RustFS
  di private network (client tidak reachable). Mitigasi: `S3_PUBLIC_URL` untuk presign
  base, atau pakai proxy fallback di mode tersebut.
- **Negatif**: CORS RustFS harus di-set agar browser bisa GET dari presigned URL
  cross-origin. Konfigurasi RustFS side, bukan task-tools.

## Open questions

1. **Share RustFS instance dengan TaskDesk atau instance baru?**
   - Share: hemat resource, tapi bucket terpisah (`task-tools-uploads` vs `uploads` TaskDesk).
   - Baru: isolasi total.
   Rekomendasi: share instance, beda bucket.
2. **Bucket lifecycle policy**: apakah perlu set di RustFS (lifecycle expire) sebagai
   backup cleanup ADR-0004? Rekomendasi: ya, sebagai defense-in-depth (TTL sama).
3. **Encryption at rest**: RustFS mendukung. Aktifkan? Rekomendasi: ya untuk prod.
4. **Presigned URL TTL**: 5 menit cukup, atau perlu configurable via env
   `S3_PRESIGN_TTL_SECS`? Rekomendasi: configurable, default 300.

## Referensi

- ADR-0004: File Cleanup (interaksi — cleanup hapus object S3 via `delete_job_files`)
- `src/domain/storage.rs` — `StorageRepository` trait
- `src/infrastructure/local_storage_repository.rs` — impl local (referensi untuk impl S3)
- `src/presentation/handlers/conversion.rs:368,516` — handler download (akan support hybrid)
- TaskDesk `.env.example` — konvensi `RUSTFS_*` env naming
- aws-sdk-s3: https://docs.rs/aws-sdk-s3
