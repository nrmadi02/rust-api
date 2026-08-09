#!/bin/sh
set -eu

: "${DATABASE_URL:?DATABASE_URL is required}"

echo "Running database migrations..."
/usr/local/bin/sqlx migrate run \
    --database-url "$DATABASE_URL"

echo "Starting task-tools..."
exec "$@"
