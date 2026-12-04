#!/usr/bin/env bash
# Pipes generated transactions through the release build and reports its time and peak memory.
# Nothing is written to disk. Needs GNU time at /usr/bin/time (Linux).
#
# Usage: scripts/benchmark.sh [rows] [seed]
set -euo pipefail

rows="${1:-10000000}"
seed="${2:-1}"
cd "$(dirname "$0")/.."

cargo build --release --quiet --bin payments-engine --example generate
report="$(mktemp)"
trap 'rm -f "$report"' EXIT

# Warnings go to /dev/null: they are part of the work but would flood the terminal.
/usr/bin/time --output="$report" --format="%e %M" \
    target/release/payments-engine <(target/release/examples/generate "$rows" "$seed") \
    > /dev/null 2> /dev/null

read -r seconds peak_kib < "$report"
echo "rows: $rows, elapsed: ${seconds} s, peak memory: $((peak_kib / 1024)) MiB"
