#!/usr/bin/env bash
set -euo pipefail

SCRIPT_DIR=$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)
RUST_REPO=$(cd -- "${SCRIPT_DIR}/.." && pwd)
ROOT="${1:-$(cd -- "${RUST_REPO}/.." && pwd)}"
GO_REPO="$ROOT/godogpaw-nnue"
TMP_DIR="${TMPDIR:-/tmp}/dogpaw-bench"
STARTPOS_FEN="rnbakabnr/9/1c5c1/p1p1p1p1p/9/9/P1P1P1P1P/1C5C1/9/RNBAKABNR w - - 0 1"
FEN_FILE="$RUST_REPO/tools/benchmark_fens.txt"
SEARCH_DEPTH="${SEARCH_DEPTH:-4}"
EVAL_ITERATIONS="${EVAL_ITERATIONS:-500}"
SEARCH_ITERATIONS="${SEARCH_ITERATIONS:-1}"
SEARCH_MODE="${SEARCH_MODE:-cold}"

mkdir -p "$TMP_DIR"

echo "Building release binaries..."
cargo build -p dogpaw-engine --example bench --release --manifest-path "$RUST_REPO/Cargo.toml" >/dev/null
(
  cd "$GO_REPO"
  go build -o "$TMP_DIR/godogpaw-ucci" .
) >/dev/null

while IFS='|' read -r name fen; do
  [ -z "$name" ] && continue
  echo
  echo "=== $name ==="
  echo "Rust eval:"
  "$RUST_REPO/target/release/examples/bench" eval "$fen" "$EVAL_ITERATIONS"

  echo
  echo "Rust search depth $SEARCH_DEPTH:"
  "$RUST_REPO/target/release/examples/bench" search "$fen" "$SEARCH_DEPTH" "$SEARCH_ITERATIONS" "$SEARCH_MODE"

  echo
  echo "Go search depth $SEARCH_DEPTH:"
  start_ms=$(date +%s%3N)
  printf 'position fen %s\ngo depth %s\nquit\n' "$fen" "$SEARCH_DEPTH" | "$TMP_DIR/godogpaw-ucci"
  end_ms=$(date +%s%3N)
  echo "wall_time_ms=$((end_ms-start_ms))"
done < "$FEN_FILE"
