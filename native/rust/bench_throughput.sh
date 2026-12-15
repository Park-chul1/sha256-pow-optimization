#!/usr/bin/env bash
# Fixed-budget SHA-256 throughput benchmark (median of RUNS runs per config).
# Usage: ./bench_throughput.sh [TRIES_PER_WORKER] [RUNS]
set -euo pipefail
cd "$(dirname "$0")"
TRIES=${1:-20000000}
RUNS=${2:-7}
cargo build --release --bin throughput >/dev/null 2>&1
echo "nproc=$(nproc)"
for b in rust openssl; do
  ./target/release/throughput --backend "$b" --tries-per-worker "$TRIES" --runs "$RUNS"
done
for b in rust-mt openssl-mt; do
  for w in 1 2; do
    ./target/release/throughput --backend "$b" --workers "$w" --tries-per-worker "$TRIES" --runs "$RUNS"
  done
done
