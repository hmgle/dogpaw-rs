#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
nnue="${DOGPAW_NNUE:-$repo_root/assets/xiangqi-c07e94a5c7cb.nnue}"
pairs="${PAIRS:-19}"
threads="${THREADS:-2}"
hash_mb="${HASH_MB:-64}"
movetime="${MOVETIME:-2s}"
nodes="${NODES:-}"
stamp="$(date +%Y%m%d-%H%M%S)"
out_dir="${OUT_DIR:-$repo_root/local/ab-tests/${stamp}-current-vs-main}"

if [[ ! -f "$nnue" ]]; then
	printf 'NNUE file not found: %s\n' "$nnue" >&2
	exit 1
fi

args=(
	--baseline-ref main
	--candidate-name current
	--pairs "$pairs"
	--threads "$threads"
	--hash "$hash_mb"
	--swap-colors true
	--shuffle-openings false
	--openings "$repo_root/openings/strength-small.txt"
	--out-dir "$out_dir"
)

if [[ -n "$nodes" ]]; then
	args+=(--nodes "$nodes")
else
	args+=(--movetime "$movetime")
fi

printf 'NNUE=%s\n' "$nnue"
printf 'output=%s\n' "$out_dir"
printf 'running current branch against main...\n'

DOGPAW_NNUE="$nnue" "$repo_root/scripts/ab_test.sh" "${args[@]}"

printf '\nReport: %s/report.md\n' "$out_dir"
printf 'Decision: %s/decision.txt\n' "$out_dir"
