#!/usr/bin/env bash
set -euo pipefail

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
BIN="${ROOT_DIR}/target/release/opengrip"

if [[ ! -x "$BIN" ]]; then
  echo "Release binary not found at $BIN"
  echo "Run: cargo build --release -p opengrip-app"
  exit 1
fi

SIZE_BYTES=$(stat -f%z "$BIN")
SIZE_MB=$(awk "BEGIN { printf \"%.2f\", $SIZE_BYTES / 1048576 }")

echo "=== OpenGrip Native macOS Footprint Benchmark ==="
echo "Binary path : $BIN"
echo "Binary size : ${SIZE_MB} MB (${SIZE_BYTES} bytes)"
echo "Architecture: $(uname -m)"
echo ""
echo "Launching OpenGrip for 2s to measure warm resident memory (RSS)..."

START_NS=$(python3 -c 'import time; print(time.perf_counter_ns())')
"$BIN" >/dev/null 2>&1 &
PID=$!

# Poll until process initializes UI or 2 seconds elapse
sleep 2
END_NS=$(python3 -c 'import time; print(time.perf_counter_ns())')

if kill -0 "$PID" 2>/dev/null; then
  RSS_KB=$(ps -o rss= -p "$PID" | tr -d ' ')
  RSS_MB=$(awk "BEGIN { printf \"%.1f\", ${RSS_KB:-0} / 1024 }")
  ELAPSED_MS=$(awk "BEGIN { printf \"%.0f\", ($END_NS - $START_NS) / 1000000 }")
  echo "Resident RSS: ${RSS_MB} MB (${RSS_KB} KB) after ${ELAPSED_MS} ms"
  kill "$PID" 2>/dev/null || true
else
  echo "Process exited before RSS sampling (headless environment?)."
fi
