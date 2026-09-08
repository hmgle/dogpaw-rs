#!/usr/bin/env python3
"""Validate that one engine build is behavior-equivalent to another.

Runs the canonical fixed-depth equivalence suite -- the search suite cases,
the benchmark positions at depth 8, and a hanging-rook case with full move
history at depth 13 -- and fails when the two engines disagree on any of
bestmove, score, depth, seldepth, nodes, or PV.  This is the gate for
behavior-preserving changes such as evaluation or search refactors.

After the equivalence gate the script measures fixed-time NPS probes, and,
when two ``bench`` example binaries are supplied, independent-evaluation
throughput.  Measurements are informational; only the fixed-depth gate
decides the exit code.

Usage:
  cargo build -p dogpaw-ucci --release
  uv run python tools/validate_equivalence.py \
      --before <previous>/target/release/dogpaw-ucci \
      --after target/release/dogpaw-ucci \
      [--bench-before PATH --bench-after PATH] [--rounds 3] [--json-out PATH]

Build bench binaries for the evaluation benchmark with:
  cargo build -p dogpaw-engine --example bench --release
"""

from __future__ import annotations

import argparse
import json
import math
import statistics
import subprocess
import sys
from pathlib import Path

REPO = Path(__file__).resolve().parent.parent
sys.path.insert(0, str(REPO / "tools"))

import nps_probe  # noqa: E402

EQUIVALENCE_FIELDS = ["bestmove", "score", "depth", "seldepth", "nodes", "pv"]
DEPTH_CAP = 127
# Full-game sequence used to exercise evaluation across a long history.
HANGING_ROOK_MOVES = (
    "h2e2 h9g7 h0g2 i9h9 b2d2 b9c7 b0c2 a9b9 a0b0 b7b3 c3c4 g6g5 "
    "c2d4 b9b4 d4c2 b4b5 c2d4 b5b4 i0h0 h7h3 f0e1 g9e7 d4c6 b4c4 "
    "c6e7 c9e7 b0b3 g5g4 g2i1 h3h5 c0a2 g4g3 e3e4 g7f5"
)


def equivalence_cases() -> list[tuple[nps_probe.Case, int]]:
    cases: list[tuple[nps_probe.Case, int]] = []
    for line in (REPO / "tools/search_suite.txt").read_text().splitlines():
        if line and not line.startswith("#"):
            name, depth, fen = line.split("|", 2)
            cases.append((nps_probe.Case(name, fen), int(depth)))
    benchmarks = nps_probe.parse_cases(REPO / "tools/benchmark_fens.txt")
    cases.extend((case, 8) for case in benchmarks)
    cases.append(
        (
            nps_probe.Case(
                "hanging_rook_history", benchmarks[0].fen + " moves " + HANGING_ROOK_MOVES
            ),
            13,
        )
    )
    return cases


def run_fixed_depth(
    before: nps_probe.Engine,
    after: nps_probe.Engine,
    cases: list[tuple[nps_probe.Case, int]],
    args: argparse.Namespace,
) -> tuple[list[dict[str, object]], list[str]]:
    rows: list[dict[str, object]] = []
    failures: list[str] = []
    for case, depth in cases:
        args.depth = depth
        before_row = nps_probe.run_engine(before, case, args)
        after_row = nps_probe.run_engine(after, case, args)
        rows.append({"case": case.name, "depth": depth, "before": before_row, "after": after_row})
        differences = {
            field: [before_row[field], after_row[field]]
            for field in EQUIVALENCE_FIELDS
            if before_row[field] != after_row[field]
        }
        if differences:
            failures.append(f"{case.name} @ depth {depth}: {differences}")
        else:
            print(f"  {case.name} @ depth {depth}: identical", flush=True)
    return rows, failures


def run_timed(
    before: nps_probe.Engine,
    after: nps_probe.Engine,
    cases: list[nps_probe.Case],
    rounds: int,
) -> tuple[list[dict[str, object]], list[dict[str, object]]]:
    rows: list[dict[str, object]] = []
    probe_args = argparse.Namespace(
        option=["Threads=1", "Hash=64"], timeout=30.0, movetime=100, depth=None
    )
    for repeat in range(rounds):
        engines = [before, after] if repeat % 2 == 0 else [after, before]
        for movetime in [100, 500]:
            probe_args.movetime = movetime
            for case in cases:
                for engine in engines:
                    row = nps_probe.run_engine(engine, case, probe_args)
                    assert row["bestmove"] and row["depth"] > 0, row
                    rows.append({**row, "engine": engine.name, "repeat": repeat, "movetime": movetime})
        print(f"Timed probe round {repeat + 1}/{rounds} complete", flush=True)

    summary: list[dict[str, object]] = []
    active_ratios: list[float] = []
    for movetime in [100, 500]:
        for case in cases:
            medians = {
                engine.name: statistics.median(
                    row["nps"]
                    for row in rows
                    if row["engine"] == engine.name
                    and row["case"] == case.name
                    and row["movetime"] == movetime
                )
                for engine in [before, after]
            }
            # Positions the capped search finishes instantly give meaningless
            # NPS; skip them in the aggregate ratio.
            completed_early = all(
                row["depth"] == DEPTH_CAP
                for row in rows
                if row["engine"] == after.name
                and row["case"] == case.name
                and row["movetime"] == movetime
            )
            entry: dict[str, object] = {
                "case": case.name,
                "movetime": movetime,
                **medians,
                "completed_early": completed_early,
            }
            if not completed_early:
                ratio = medians[after.name] / medians[before.name]
                entry["nps_ratio"] = ratio
                active_ratios.append(ratio)
            summary.append(entry)
    geometric_mean = (
        math.prod(active_ratios) ** (1 / len(active_ratios)) if active_ratios else 1.0
    )
    return rows, [{"nps_ratio_geometric_mean": geometric_mean, "cases": summary}]


def run_eval(
    bench_before: Path,
    bench_after: Path,
    cases: list[nps_probe.Case],
    rounds: int,
) -> tuple[list[dict[str, object]], list[dict[str, object]]]:
    rows: list[dict[str, object]] = []
    for repeat in range(rounds):
        binaries = [bench_before, bench_after] if repeat % 2 == 0 else [bench_after, bench_before]
        for case in cases:
            for binary in binaries:
                output = subprocess.check_output(
                    [str(binary), "eval", case.fen, "50000"], cwd=REPO, text=True, timeout=30
                )
                values = dict(line.split("=", 1) for line in output.splitlines() if "=" in line)
                rows.append(
                    {
                        "binary": str(binary),
                        "case": case.name,
                        "repeat": repeat,
                        "score": int(values["score"]),
                        "ns": int(values["time_per_iter_ns"]),
                    }
                )
    summary: list[dict[str, object]] = []
    for case in cases:
        by_binary: dict[str, list[int]] = {}
        for row in rows:
            if row["case"] == case.name:
                by_binary.setdefault(str(row["binary"]), []).append(int(row["ns"]))
        before_ns = statistics.median(by_binary[str(bench_before)])
        after_ns = statistics.median(by_binary[str(bench_after)])
        summary.append(
            {
                "case": case.name,
                "before_ns": before_ns,
                "after_ns": after_ns,
                "speedup": before_ns / after_ns,
            }
        )
    return rows, summary


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument("--before", required=True, type=Path, help="Reference engine binary.")
    parser.add_argument("--after", required=True, type=Path, help="Candidate engine binary.")
    parser.add_argument("--bench-before", type=Path, help="Reference bench example binary.")
    parser.add_argument("--bench-after", type=Path, help="Candidate bench example binary.")
    parser.add_argument("--rounds", type=int, default=3, help="Measurement rounds. Default: 3")
    parser.add_argument("--json-out", type=Path, help="Write raw results to this file.")
    args = parser.parse_args()

    if (args.bench_before is None) != (args.bench_after is None):
        parser.error("--bench-before and --bench-after must be given together")

    before = nps_probe.Engine("before", "ucci", args.before, REPO)
    after = nps_probe.Engine("after", "ucci", args.after, REPO)

    print("Fixed-depth equivalence:", flush=True)
    fixed_args = argparse.Namespace(
        option=["Threads=1", "Hash=64"], timeout=30.0, movetime=500, depth=None
    )
    fixed_rows, failures = run_fixed_depth(before, after, equivalence_cases(), fixed_args)
    if failures:
        for failure in failures:
            print(f"MISMATCH {failure}", file=sys.stderr)
        print(f"equivalence FAILED: {len(failures)} case(s)", file=sys.stderr)
        return 1
    print(f"equivalence passed: {len(fixed_rows)} cases identical", flush=True)

    benchmarks = nps_probe.parse_cases(REPO / "tools/benchmark_fens.txt")
    timed_rows, timed_summary = run_timed(before, after, benchmarks, args.rounds)
    for entry in timed_summary:
        print(
            f"NPS ratio (geometric mean, active cases): "
            f"{entry['nps_ratio_geometric_mean']:.3f}",
            flush=True,
        )

    eval_summary: list[dict[str, object]] = []
    if args.bench_before and args.bench_after:
        _, eval_summary = run_eval(args.bench_before, args.bench_after, benchmarks, args.rounds)
        for entry in eval_summary:
            print(
                f"eval {entry['case']}: {entry['before_ns']:.0f} -> {entry['after_ns']:.0f} ns "
                f"(speedup {entry['speedup']:.3f})",
                flush=True,
            )

    if args.json_out:
        args.json_out.write_text(
            json.dumps(
                {"fixed_depth": fixed_rows, "timed": timed_rows, "timed_summary": timed_summary,
                 "eval": eval_summary},
                indent=2,
            )
            + "\n"
        )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
