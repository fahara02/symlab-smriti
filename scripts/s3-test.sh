#!/bin/sh
# Runs the S3-compatible place's tests (the store's, the layout's and the engine's) against a
# MinIO server started here on localhost.
# Downloads the server binary into a temporary folder, starts it with an invented account,
# runs the tests, then stops the server and removes the binary and its data.
# Usage (from the workspace root, inside a Linux container): sh scripts/s3-test.sh [cargo test args]
set -eu
work=$(mktemp -d)
server=
trap 'kill "$server" 2>/dev/null || true; rm -rf "$work"' EXIT
# dl.min.io no longer serves community server binaries (410 Gone since 2025), so this takes a
# community build of the same MinIO server source from GitHub, pinned by its SHA-256.
release=RELEASE.2026-12-16T00-00-00Z
tarball=silo_20261216000000.0.0_linux_amd64.tar.gz
sum=48145b42e519e1e0e60335e84780b490597825ca72c9ba324dc8e90cacbf61e5
curl -fsSL -o "$work/server.tar.gz" "https://github.com/pgsty/silo/releases/download/$release/$tarball"
echo "$sum  $work/server.tar.gz" | sha256sum -c - >/dev/null
mkdir -p "$work/unpacked"
tar -xzf "$work/server.tar.gz" -C "$work/unpacked"
rm -f "$work/server.tar.gz"
found=$(find "$work/unpacked" -type f \( -name minio -o -name silo \) | head -1)
mv "$found" "$work/minio"
rm -rf "$work/unpacked"
chmod +x "$work/minio"
mkdir -p "$work/data"
MINIO_ROOT_USER=smriti-test MINIO_ROOT_PASSWORD=invented-secret-0123 \
  "$work/minio" server "$work/data" --address 127.0.0.1:9123 --quiet >"$work/log" 2>&1 &
server=$!
i=0
until curl -fs http://127.0.0.1:9123/minio/health/live >/dev/null 2>&1; do
  i=$((i + 1)); [ "$i" -gt 60 ] && { cat "$work/log"; exit 1; }; sleep 1
done
"$work/minio" --version | head -1
SMRITI_S3_ENDPOINT=http://127.0.0.1:9123 SMRITI_S3_ACCESS=smriti-test \
SMRITI_S3_SECRET=invented-secret-0123 sh -c "cargo test -p smriti-store --test s3_contract $* -- --nocapture --test-threads=4 && cargo test -p smriti-layout --test native_s3 -- --nocapture && cargo test -p smriti-engine --test s3_place -- --nocapture"
