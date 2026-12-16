#!/usr/bin/env bash
set -euo pipefail
export LC_ALL=C

# Cross-platform startup, binary size, and warm RSS footprint benchmark & regression check.
#
# Usage:
#   ./scripts/bench-startup.sh [binary-path]
#     [--bin <path>]
#     [--size-only]
#     [--max-binary-mb <N>]
#     [--max-rss-mb <N>]
#     [--json <output.json>]

ROOT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
OS_NAME="$(uname -s)"
ARCH_NAME="$(uname -m)"
BIN_NAME="opengrip"
if [[ "$OS_NAME" == MINGW* || "$OS_NAME" == MSYS* || "$OS_NAME" == CYGWIN* ]]; then
  BIN_NAME="opengrip.exe"
fi

BIN="${ROOT_DIR}/target/release/${BIN_NAME}"
SIZE_ONLY=0
MAX_BINARY_MB=""
MAX_RSS_MB=""
JSON_OUT=""

while [[ $# -gt 0 ]]; do
  case "$1" in
    --bin)
      BIN="$2"
      shift 2
      ;;
    --size-only)
      SIZE_ONLY=1
      shift
      ;;
    --max-binary-mb)
      MAX_BINARY_MB="$2"
      shift 2
      ;;
    --max-rss-mb)
      MAX_RSS_MB="$2"
      shift 2
      ;;
    --json)
      JSON_OUT="$2"
      shift 2
      ;;
    -h|--help)
      sed -n '3,14p' "$0"
      exit 0
      ;;
    *)
      BIN="$1"
      shift
      ;;
  esac
done

if [[ ! -f "$BIN" ]]; then
  echo "Release binary not found at $BIN" >&2
  echo "Run: cargo build --release -p opengrip-app" >&2
  exit 1
fi

file_size_bytes() {
  local path="$1"
  if [[ "$OS_NAME" == "Darwin" ]]; then
    stat -f%z "$path"
  elif stat -c%s "$path" >/dev/null 2>&1; then
    stat -c%s "$path"
  else
    wc -c < "$path" | tr -d ' '
  fi
}

now_ns() {
  if command -v python3 >/dev/null 2>&1; then
    python3 -c 'import time; print(time.perf_counter_ns())'
  elif command -v python >/dev/null 2>&1; then
    python -c 'import time; print(time.perf_counter_ns())'
  else
    echo "$(( $(date +%s) * 1000000000 ))"
  fi
}

sample_rss_kb() {
  local pid="$1"
  if [[ -r "/proc/${pid}/status" ]]; then
    awk '/^VmRSS:/ { print $2; exit }' "/proc/${pid}/status"
  else
    ps -o rss= -p "$pid" 2>/dev/null | tr -d ' '
  fi
}

SIZE_BYTES="$(file_size_bytes "$BIN")"
SIZE_MB="$(awk "BEGIN { printf \"%.2f\", $SIZE_BYTES / 1048576 }")"
RSS_KB="null"
RSS_MB="null"
ELAPSED_MS="null"
BUDGET_OK=true

echo "=== OpenGrip Native Footprint Benchmark (${OS_NAME} / ${ARCH_NAME}) ==="
echo "Binary path : $BIN"
echo "Binary size : ${SIZE_MB} MB (${SIZE_BYTES} bytes)"

if [[ "$SIZE_ONLY" -eq 0 ]]; then
  echo ""
  echo "Launching OpenGrip for 2s to measure warm resident memory (RSS)..."

  START_NS="$(now_ns)"
  "$BIN" >/dev/null 2>&1 &
  PID=$!

  sleep 2
  END_NS="$(now_ns)"

  if kill -0 "$PID" 2>/dev/null; then
    SAMPLED_KB="$(sample_rss_kb "$PID")"
    RSS_KB="${SAMPLED_KB:-0}"
    RSS_MB="$(awk "BEGIN { printf \"%.1f\", ${RSS_KB} / 1024 }")"
    ELAPSED_MS="$(awk "BEGIN { printf \"%.0f\", ($END_NS - $START_NS) / 1000000 }")"
    echo "Resident RSS: ${RSS_MB} MB (${RSS_KB} KB) after ${ELAPSED_MS} ms"
    kill "$PID" 2>/dev/null || true
  else
    echo "Process exited before RSS sampling (headless environment?)."
  fi
fi

if [[ -n "$MAX_BINARY_MB" ]]; then
  EXCEEDS_BIN="$(awk "BEGIN { print ($SIZE_MB > $MAX_BINARY_MB) ? 1 : 0 }")"
  if [[ "$EXCEEDS_BIN" -eq 1 ]]; then
    echo "REGRESSION: binary size ${SIZE_MB} MB exceeds budget ${MAX_BINARY_MB} MB" >&2
    BUDGET_OK=false
  fi
fi

if [[ -n "$MAX_RSS_MB" && "$RSS_MB" != "null" ]]; then
  EXCEEDS_RSS="$(awk "BEGIN { print ($RSS_MB > $MAX_RSS_MB) ? 1 : 0 }")"
  if [[ "$EXCEEDS_RSS" -eq 1 ]]; then
    echo "REGRESSION: warm RSS ${RSS_MB} MB exceeds budget ${MAX_RSS_MB} MB" >&2
    BUDGET_OK=false
  fi
fi

if [[ -n "$JSON_OUT" ]]; then
  mkdir -p "$(dirname "$JSON_OUT")"
  cat > "$JSON_OUT" <<EOF
{
  "os": "${OS_NAME}",
  "arch": "${ARCH_NAME}",
  "binary_path": "${BIN}",
  "binary_bytes": ${SIZE_BYTES},
  "binary_mb": ${SIZE_MB},
  "rss_kb": ${RSS_KB},
  "rss_mb": ${RSS_MB},
  "elapsed_ms": ${ELAPSED_MS},
  "budget_ok": ${BUDGET_OK}
}
EOF
  echo "Wrote report: $JSON_OUT"
fi

if [[ "$BUDGET_OK" != "true" ]]; then
  exit 1
fi
