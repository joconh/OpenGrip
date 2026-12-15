#!/usr/bin/env bash
set -euo pipefail

# Local test coverage runner for OpenGrip using cargo-llvm-cov.
# Usage:
#   ./scripts/coverage.sh                  # Workspace summary + HTML + LCOV
#   ./scripts/coverage.sh --summary-only   # Workspace summary only
#   ./scripts/coverage.sh -p opengrip-sql  # Single-crate summary + HTML

if ! command -v cargo-llvm-cov >/dev/null 2>&1; then
  echo "error: cargo-llvm-cov not found." >&2
  echo "Install with: rustup component add llvm-tools-preview && cargo install cargo-llvm-cov --locked" >&2
  exit 1
fi

if [ "$#" -gt 0 ]; then
  exec cargo llvm-cov "$@"
fi

echo "==> Running workspace coverage (HTML + LCOV + summary)"
mkdir -p target/llvm-cov
cargo llvm-cov --workspace --lcov --output-path target/llvm-cov/lcov.info
cargo llvm-cov report --html
cargo llvm-cov report --summary-only
echo ""
echo "HTML report: target/llvm-cov/html/index.html"
echo "LCOV report: target/llvm-cov/lcov.info"
