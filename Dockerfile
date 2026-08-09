# syntax=docker/dockerfile:1.7
# BuildKit-enabled (syntax directive enables cache mounts & advanced features).

FROM rust:1.95-bookworm AS builder

ENV DEBIAN_FRONTEND=noninteractive \
    CARGO_TERM_COLOR=always

RUN apt-get update && apt-get install -y --no-install-recommends \
    postgresql \
    postgresql-client \
    libssl-dev \
    pkg-config \
    ca-certificates \
    && rm -rf /var/lib/apt/lists/*

RUN cargo install sqlx-cli \
    --version 0.9.0 \
    --locked \
    --no-default-features \
    --features native-tls,postgres

WORKDIR /app

# ── Dependency caching (M1) ──────────────────────────────────────────────────
# Copy manifests first, build a throwaway binary to compile dependencies.
# As long as Cargo.toml/Cargo.lock don't change, this layer is cached and the
# subsequent source-only build is fast.
COPY Cargo.toml Cargo.lock ./
COPY src/lib.rs src/main.rs ./src/
RUN mkdir -p src && \
    echo "" > src/lib.rs && \
    echo "fn main() {}" > src/main.rs

# TODO(M2, follow-up): replace the live-DB build with offline SQLx cache.
#   1. Run locally:  cargo sqlx prepare -- --features runtime-tokio,tls-native-tls,postgres,uuid,chrono
#   2. Commit the generated .sqlx/ directory.
#   3. Set ENV SQLX_OFFLINE=true below and delete the `service postgresql start`
#      block + postgresql/postgresql-client from the builder deps. The build will
#      then be fully offline & reproducible.
RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    service postgresql start \
    && su - postgres -c "psql -v ON_ERROR_STOP=1 -c \"CREATE USER sqlx_build WITH PASSWORD 'sqlx_build';\" -c \"CREATE DATABASE task_tools OWNER sqlx_build;\"" \
    && DATABASE_URL=postgres://sqlx_build:sqlx_build@127.0.0.1:5432/task_tools \
       sqlx migrate run \
    && DATABASE_URL=postgres://sqlx_build:sqlx_build@127.0.0.1:5432/task_tools \
       cargo build --release

# ── Real build (source change only → fast incremental) ───────────────────────
COPY . .

RUN --mount=type=cache,target=/usr/local/cargo/registry \
    --mount=type=cache,target=/app/target \
    service postgresql start \
    && DATABASE_URL=postgres://sqlx_build:sqlx_build@127.0.0.1:5432/task_tools \
       cargo build --release \
    && cp /app/target/release/task-tools /tmp/task-tools

# ──────────────────────────────────────────────────────────────────────────────
FROM debian:bookworm-slim AS runtime

ENV DEBIAN_FRONTEND=noninteractive

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    libssl3 \
    ghostscript \
    poppler-utils \
    python3 \
    python3-pip \
    fonts-liberation \
    fonts-dejavu \
    fonts-noto \
    # unoconvert: the thin client that talks to the unoserver daemon (sidecar in
    # compose.yml). The app shells out to `unoconvert` (NOT `unoserver`) via
    # Command::new("unoconvert") in src/infrastructure/unoserver_client.rs.
    # Installing only the client avoids pulling in LibreOffice (which the daemon
    # sidecar provides) and makes the image's intent unambiguous.
    && pip3 install --no-cache-dir --break-system-packages unoconvert \
    && rm -rf /var/lib/apt/lists/*

RUN groupadd --system tasktools \
    && useradd --system \
       --gid tasktools \
       --home-dir /app \
       --shell /usr/sbin/nologin \
       tasktools \
    && mkdir -p /app/storage \
    && chown -R tasktools:tasktools /app

WORKDIR /app

COPY --from=builder /tmp/task-tools /usr/local/bin/task-tools
COPY --from=builder /usr/local/cargo/bin/sqlx /usr/local/bin/sqlx
COPY migrations /app/migrations
COPY docker/entrypoint.sh /usr/local/bin/task-tools-entrypoint

RUN chmod +x /usr/local/bin/task-tools-entrypoint \
    && chown -R tasktools:tasktools /app

USER tasktools

# EXPOSE documents the default container port (app listens on $PORT, default 3000).
# The actual port is controlled by the PORT env var at runtime — set CONTAINER_PORT
# in compose.yml to match if you change it. EXPOSE is informational only; it does
# not affect binding.
EXPOSE ${PORT:-3000}

HEALTHCHECK --interval=15s --timeout=5s --start-period=20s --retries=5 \
    CMD curl --fail http://127.0.0.1:3000/ || exit 1

ENTRYPOINT ["/usr/local/bin/task-tools-entrypoint"]
CMD ["/usr/local/bin/task-tools"]
