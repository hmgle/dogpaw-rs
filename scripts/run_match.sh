#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

usage() {
  cat <<'EOF'
Usage:
  scripts/run_match.sh [arena args...]

This is a repository-local wrapper around the Go arena runner in
`godogpaw-nnue/cmd/arena`. It keeps Go build/module caches under
`dogpaw-rs/local/.cache` and forwards all remaining arguments to the arena.

Arena repo resolution order:
  1. DOGPAW_ARENA_REPO
  2. CHESS_X_ROOT/godogpaw-nnue
  3. ../godogpaw-nnue relative to this repository

If `-out-dir` is omitted, the wrapper writes match artifacts to:
  local/matches/<timestamp>-<engine-a-name>-vs-<engine-b-name>

Example:
  scripts/run_match.sh \
    -engine-a "$PWD/target/release/dogpaw-ucci" \
    -engine-b /tmp/godogpaw-ucci \
    -engine-a-name dogpaw-rs \
    -engine-b-name godogpaw-go \
    -pairs 6 \
    -movetime 100ms \
    -swap-colors=true \
    -common-option "Threads=1" \
    -common-option "Hash=64" \
    -openings openings/regression-template.txt
EOF
}

if (($# > 0)); then
  case "$1" in
    -h|--help)
      usage
      exit 0
      ;;
  esac
fi

resolve_arena_repo() {
  local candidates=()
  if [[ -n "${DOGPAW_ARENA_REPO:-}" ]]; then
    candidates+=("$DOGPAW_ARENA_REPO")
  fi
  if [[ -n "${CHESS_X_ROOT:-}" ]]; then
    candidates+=("$CHESS_X_ROOT/godogpaw-nnue")
  fi
  candidates+=("$repo_root/../godogpaw-nnue")

  local candidate
  for candidate in "${candidates[@]}"; do
    if [[ -d "$candidate/cmd/arena" && -f "$candidate/go.mod" ]]; then
      printf '%s\n' "$candidate"
      return 0
    fi
  done

  printf 'error: could not locate the arena repository.\n' >&2
  printf 'Set DOGPAW_ARENA_REPO or CHESS_X_ROOT, or place godogpaw-nnue next to dogpaw-rs.\n' >&2
  return 1
}

sanitize_name() {
  printf '%s' "$1" | tr -cs '[:alnum:]._-' '-'
}

if ! command -v go >/dev/null 2>&1; then
  printf 'error: `go` is required to run the arena wrapper.\n' >&2
  exit 1
fi

arena_repo="$(resolve_arena_repo)"
mkdir -p "$repo_root/local/.cache/go-build" "$repo_root/local/.cache/go-mod" "$repo_root/local/matches"

engine_a_name="engine-a"
engine_b_name="engine-b"
have_out_dir=false

args=("$@")
for ((i = 0; i < ${#args[@]}; i++)); do
  case "${args[$i]}" in
    -out-dir)
      have_out_dir=true
      ((i += 1))
      ;;
    -engine-a-name)
      engine_a_name="${args[$((i + 1))]}"
      ((i += 1))
      ;;
    -engine-b-name)
      engine_b_name="${args[$((i + 1))]}"
      ((i += 1))
      ;;
  esac
done

if [[ "$have_out_dir" == false ]]; then
  timestamp="$(date +%Y%m%d-%H%M%S)"
  out_dir="$repo_root/local/matches/${timestamp}-$(sanitize_name "$engine_a_name")-vs-$(sanitize_name "$engine_b_name")"
  printf 'match artifacts: %s\n' "$out_dir" >&2
  set -- "$@" -out-dir "$out_dir"
fi

(
  cd "$arena_repo"
  exec env \
    GOCACHE="$repo_root/local/.cache/go-build" \
    GOMODCACHE="$repo_root/local/.cache/go-mod" \
    go run ./cmd/arena "$@"
)
