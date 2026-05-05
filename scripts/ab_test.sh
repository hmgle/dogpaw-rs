#!/usr/bin/env bash
set -euo pipefail

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"

usage() {
  cat <<'EOF'
Usage:
  scripts/ab_test.sh [options]

Default behavior:
  - build the candidate from the current working tree
  - build the baseline from git ref `HEAD` in a temporary worktree
  - run a short A/B match through scripts/run_match.sh
  - write match artifacts under local/ab-tests/
  - print and persist an accept/reject/inconclusive decision

Common examples:
  scripts/ab_test.sh
  scripts/ab_test.sh --baseline-ref HEAD~1 --pairs 12 --movetime 200ms
  scripts/ab_test.sh --baseline-bin /tmp/dogpaw-baseline --candidate-bin /tmp/dogpaw-test

Options:
  --baseline-ref REF         Baseline git ref to build in a temp worktree. Default: HEAD
  --baseline-bin PATH        Use an existing baseline binary instead of building a ref
  --baseline-dir PATH        Working directory for the baseline engine
  --baseline-name NAME       Display name for the baseline engine
  --baseline-option OPT      Engine-B-only setoption, repeatable

  --candidate-bin PATH       Use an existing candidate binary instead of building current tree
  --candidate-dir PATH       Working directory for the candidate engine
  --candidate-name NAME      Display name for the candidate engine
  --candidate-option OPT     Engine-A-only setoption, repeatable

  --pairs N                  Opening pairs to play. Default: 6
  --movetime DUR             Fixed movetime. Default: 100ms
  --depth N                  Fixed depth instead of movetime
  --nodes N                  Fixed nodes instead of movetime
  --time DUR                 Clock time per side
  --increment DUR            Clock increment per move
  --movestogo N              Optional moves-to-go hint for clock mode
  --openings PATH            Openings file. Default: openings/strength-small.txt
  --threads N                Adds `Threads=N` as a common option. Default: 1
  --hash N                   Adds `Hash=N` as a common option. Default: 64
  --seed N                   Opening RNG seed. Default: 1
  --swap-colors BOOL         Default: true
  --shuffle-openings BOOL    Default: false
  --out-dir PATH             Match artifact directory
  --report-name NAME         Report basename. Default: report
  --protocol-log             Forward `-protocol-log` to arena
  --arena-arg ARG            Extra raw argument forwarded to scripts/run_match.sh, repeatable
  --common-option OPT        Common setoption applied to both engines, repeatable

  --accept-score FLOAT       Accept threshold on score. Default: 0.55
  --accept-los FLOAT         Accept threshold on LOS [0,1]. Default: 0.70
  --reject-score FLOAT       Reject threshold on score. Default: 0.45
  --reject-los FLOAT         Reject threshold on LOS [0,1]. Default: 0.30

  --keep-worktree            Keep the temporary baseline worktree after the run
  -h, --help                 Show this help text
EOF
}

abs_path() {
  local path="$1"
  if [[ -d "$path" ]]; then
    (cd "$path" && pwd)
  else
    (cd "$(dirname "$path")" && printf '%s/%s\n' "$(pwd)" "$(basename "$path")")
  fi
}

slugify() {
  printf '%s' "$1" | tr -cs '[:alnum:]._-' '-'
}

run_python() {
  if command -v uv >/dev/null 2>&1; then
    uv run python "$@"
  elif command -v python3 >/dev/null 2>&1; then
    python3 "$@"
  else
    printf 'error: need `uv` or `python3` to parse arena summaries.\n' >&2
    exit 1
  fi
}

if (($# > 0)); then
  case "$1" in
    -h|--help)
      usage
      exit 0
      ;;
  esac
fi

baseline_ref="HEAD"
baseline_bin=""
baseline_dir=""
baseline_name=""
candidate_bin=""
candidate_dir="$repo_root"
candidate_name="dogpaw-rs-candidate"
pairs=6
movetime="100ms"
depth=""
nodes=""
clock_time=""
increment=""
moves_to_go=""
openings="$repo_root/openings/strength-small.txt"
threads=1
hash_mb=64
seed=1
swap_colors=true
shuffle_openings=false
out_dir=""
report_name="report"
protocol_log=false
accept_score=0.55
accept_los=0.70
reject_score=0.45
reject_los=0.30
keep_worktree=false

declare -a common_options=()
declare -a candidate_options=()
declare -a baseline_options=()
declare -a arena_args=()

while (($# > 0)); do
  case "$1" in
    --baseline-ref)
      baseline_ref="$2"
      shift 2
      ;;
    --baseline-bin)
      baseline_bin="$(abs_path "$2")"
      shift 2
      ;;
    --baseline-dir)
      baseline_dir="$(abs_path "$2")"
      shift 2
      ;;
    --baseline-name)
      baseline_name="$2"
      shift 2
      ;;
    --baseline-option)
      baseline_options+=("$2")
      shift 2
      ;;
    --candidate-bin)
      candidate_bin="$(abs_path "$2")"
      shift 2
      ;;
    --candidate-dir)
      candidate_dir="$(abs_path "$2")"
      shift 2
      ;;
    --candidate-name)
      candidate_name="$2"
      shift 2
      ;;
    --candidate-option)
      candidate_options+=("$2")
      shift 2
      ;;
    --pairs)
      pairs="$2"
      shift 2
      ;;
    --movetime)
      movetime="$2"
      shift 2
      ;;
    --depth)
      depth="$2"
      shift 2
      ;;
    --nodes)
      nodes="$2"
      shift 2
      ;;
    --time)
      clock_time="$2"
      shift 2
      ;;
    --increment)
      increment="$2"
      shift 2
      ;;
    --movestogo)
      moves_to_go="$2"
      shift 2
      ;;
    --openings)
      openings="$(abs_path "$2")"
      shift 2
      ;;
    --threads)
      threads="$2"
      shift 2
      ;;
    --hash)
      hash_mb="$2"
      shift 2
      ;;
    --seed)
      seed="$2"
      shift 2
      ;;
    --swap-colors)
      swap_colors="$2"
      shift 2
      ;;
    --shuffle-openings)
      shuffle_openings="$2"
      shift 2
      ;;
    --out-dir)
      out_dir="$(abs_path "$2")"
      shift 2
      ;;
    --report-name)
      report_name="$2"
      shift 2
      ;;
    --protocol-log)
      protocol_log=true
      shift
      ;;
    --arena-arg)
      arena_args+=("$2")
      shift 2
      ;;
    --common-option)
      common_options+=("$2")
      shift 2
      ;;
    --accept-score)
      accept_score="$2"
      shift 2
      ;;
    --accept-los)
      accept_los="$2"
      shift 2
      ;;
    --reject-score)
      reject_score="$2"
      shift 2
      ;;
    --reject-los)
      reject_los="$2"
      shift 2
      ;;
    --keep-worktree)
      keep_worktree=true
      shift
      ;;
    -h|--help)
      usage
      exit 0
      ;;
    *)
      printf 'error: unknown option %s\n\n' "$1" >&2
      usage >&2
      exit 1
      ;;
  esac
done

if [[ -n "$baseline_bin" && "$baseline_ref" != "HEAD" ]]; then
  printf 'error: --baseline-bin and --baseline-ref are mutually exclusive.\n' >&2
  exit 1
fi

if [[ -n "$depth" || -n "$nodes" || -n "$clock_time" ]]; then
  movetime=""
fi

if ! command -v cargo >/dev/null 2>&1; then
  printf 'error: `cargo` is required.\n' >&2
  exit 1
fi

if ! git -C "$repo_root" rev-parse --is-inside-work-tree >/dev/null 2>&1; then
  printf 'error: %s is not a git repository.\n' "$repo_root" >&2
  exit 1
fi

mkdir -p "$repo_root/local/ab-tests"

baseline_worktree=""
cleanup() {
  if [[ -n "$baseline_worktree" && "$keep_worktree" != true ]]; then
    git -C "$repo_root" worktree remove --force "$baseline_worktree" >/dev/null 2>&1 || true
    rm -rf "$baseline_worktree"
  fi
}
trap cleanup EXIT

if [[ -z "$candidate_bin" ]]; then
  printf 'building candidate from current working tree...\n' >&2
  cargo build -p dogpaw-ucci --release --manifest-path "$repo_root/Cargo.toml" >/dev/null
  candidate_bin="$repo_root/target/release/dogpaw-ucci"
fi

if [[ -z "$baseline_bin" ]]; then
  baseline_worktree="$(mktemp -d "${TMPDIR:-/tmp}/dogpaw-rs-baseline.XXXXXX")"
  printf 'building baseline from %s in %s...\n' "$baseline_ref" "$baseline_worktree" >&2
  git -C "$repo_root" worktree add --detach "$baseline_worktree" "$baseline_ref" >/dev/null
  cargo build -p dogpaw-ucci --release --manifest-path "$baseline_worktree/Cargo.toml" >/dev/null
  baseline_bin="$baseline_worktree/target/release/dogpaw-ucci"
  if [[ -z "$baseline_dir" ]]; then
    baseline_dir="$baseline_worktree"
  fi
fi

if [[ -z "$baseline_dir" ]]; then
  baseline_dir="$(dirname "$baseline_bin")"
fi

if [[ ! -x "$candidate_bin" ]]; then
  printf 'error: candidate binary is not executable: %s\n' "$candidate_bin" >&2
  exit 1
fi
if [[ ! -x "$baseline_bin" ]]; then
  printf 'error: baseline binary is not executable: %s\n' "$baseline_bin" >&2
  exit 1
fi

if [[ -z "$baseline_name" ]]; then
  if [[ -n "$baseline_worktree" ]]; then
    baseline_name="dogpaw-rs-baseline-$(slugify "$baseline_ref")"
  else
    baseline_name="dogpaw-rs-baseline"
  fi
fi

if [[ -z "$out_dir" ]]; then
  timestamp="$(date +%Y%m%d-%H%M%S)"
  out_dir="$repo_root/local/ab-tests/${timestamp}-$(slugify "$candidate_name")-vs-$(slugify "$baseline_name")"
fi

run_args=(
  -engine-a "$candidate_bin"
  -engine-b "$baseline_bin"
  -engine-a-name "$candidate_name"
  -engine-b-name "$baseline_name"
  -engine-a-dir "$candidate_dir"
  -engine-b-dir "$baseline_dir"
  -pairs "$pairs"
  -swap-colors="$swap_colors"
  -shuffle-openings="$shuffle_openings"
  -seed "$seed"
  -out-dir "$out_dir"
  -openings "$openings"
  -common-option "Threads=$threads"
  -common-option "Hash=$hash_mb"
)

if [[ -n "$movetime" ]]; then
  run_args+=(-movetime "$movetime")
fi
if [[ -n "$depth" ]]; then
  run_args+=(-depth "$depth")
fi
if [[ -n "$nodes" ]]; then
  run_args+=(-nodes "$nodes")
fi
if [[ -n "$clock_time" ]]; then
  run_args+=(-time "$clock_time")
fi
if [[ -n "$increment" ]]; then
  run_args+=(-increment "$increment")
fi
if [[ -n "$moves_to_go" ]]; then
  run_args+=(-movestogo "$moves_to_go")
fi
if [[ "$protocol_log" == true ]]; then
  run_args+=(-protocol-log)
fi

for option in "${common_options[@]}"; do
  run_args+=(-common-option "$option")
done
for option in "${candidate_options[@]}"; do
  run_args+=(-engine-a-option "$option")
done
for option in "${baseline_options[@]}"; do
  run_args+=(-engine-b-option "$option")
done
for arg in "${arena_args[@]}"; do
  run_args+=("$arg")
done

printf 'running A/B match: %s vs %s\n' "$candidate_name" "$baseline_name" >&2
set +e
"$repo_root/scripts/run_match.sh" "${run_args[@]}"
match_rc=$?
set -e
if ((match_rc != 0)); then
  printf 'error: match run failed with exit code %d\n' "$match_rc" >&2
  exit "$match_rc"
fi

summary_file="$out_dir/summary.json"
decision_json="$out_dir/decision.json"
decision_txt="$out_dir/decision.txt"
report_json="$out_dir/${report_name}.json"
report_md="$out_dir/${report_name}.md"

run_python "$repo_root/tools/summarize_match.py" "$out_dir" \
  --json-out "$report_json" \
  --markdown-out "$report_md" \
  --decision-out "$decision_txt" \
  --accept-score "$accept_score" \
  --accept-los "$accept_los" \
  --reject-score "$reject_score" \
  --reject-los "$reject_los"

cp "$report_json" "$decision_json"
printf 'report_json=%s\n' "$report_json"
printf 'report_md=%s\n' "$report_md"
printf 'decision_txt=%s\n' "$decision_txt"
