#!/usr/bin/env python3
from __future__ import annotations

import argparse
import json
import re
import subprocess
import time
from dataclasses import dataclass
from pathlib import Path

INFO_RE = re.compile(
    r"^info depth (?P<depth>\d+) seldepth (?P<seldepth>\d+) multipv (?P<multipv>\d+) "
    r"score cp (?P<score>-?\d+) nodes (?P<nodes>\d+) nps (?P<nps>\d+) "
    r"hashfull (?P<hashfull>\d+) tthits (?P<tthits>\d+) qnodes (?P<qnodes>\d+) "
    r"betacuts (?P<betacuts>\d+) time (?P<time>\d+) pv(?P<pv>.*)$"
)


@dataclass(frozen=True)
class Engine:
    name: str
    path: Path
    workdir: Path | None


@dataclass(frozen=True)
class Case:
    name: str
    fen: str


def parse_engine(value: str) -> Engine:
    parts = value.split("=", 1)
    if len(parts) == 2:
        name, path = parts
    else:
        path = value
        name = Path(value).name
    return Engine(name=name, path=Path(path), workdir=None)


def parse_cases(path: Path) -> list[Case]:
    cases: list[Case] = []
    for raw_line in path.read_text().splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        name, fen = line.split("|", 1)
        cases.append(Case(name=name, fen=fen))
    return cases


def run_engine(engine: Engine, case: Case, args: argparse.Namespace) -> dict[str, object]:
    proc = subprocess.Popen(
        [str(engine.path)],
        cwd=engine.workdir,
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=1,
    )
    assert proc.stdin is not None
    assert proc.stdout is not None

    for option in args.option:
        if "=" in option:
            name, value = option.split("=", 1)
            proc.stdin.write(f"setoption {name} value {value}\n")
        else:
            proc.stdin.write(f"setoption {option}\n")
    proc.stdin.write(f"position fen {case.fen}\n")
    if args.depth is not None:
        proc.stdin.write(f"go depth {args.depth}\n")
    else:
        proc.stdin.write(f"go movetime {args.movetime}\n")
    proc.stdin.flush()

    bestmove = ""
    last_info: dict[str, str] = {}
    started = time.monotonic()
    timeout = max(args.timeout, args.movetime / 1000.0 + 5.0)
    while time.monotonic() - started < timeout:
        line = proc.stdout.readline()
        if not line:
            break
        line = line.strip()
        match = INFO_RE.match(line)
        if match:
            last_info = match.groupdict()
        if line.startswith("bestmove "):
            bestmove = line.split()[1]
            break

    try:
        proc.stdin.write("quit\n")
        proc.stdin.flush()
        proc.stdin.close()
        proc.wait(timeout=2)
    except Exception:
        proc.kill()

    def as_int(key: str) -> int:
        return int(last_info.get(key, 0) or 0)

    return {
        "engine": engine.name,
        "case": case.name,
        "bestmove": bestmove,
        "depth": as_int("depth"),
        "seldepth": as_int("seldepth"),
        "score": as_int("score"),
        "nodes": as_int("nodes"),
        "qnodes": as_int("qnodes"),
        "nps": as_int("nps"),
        "time_ms": as_int("time"),
        "pv": last_info.get("pv", "").strip(),
    }


def markdown(rows: list[dict[str, object]], engines: list[Engine]) -> str:
    by_case: dict[str, dict[str, dict[str, object]]] = {}
    for row in rows:
        by_case.setdefault(str(row["case"]), {})[str(row["engine"])] = row

    lines = []
    if len(engines) == 1:
        lines.append("| Case | Best | Depth | Nodes | NPS | Time ms | Score | PV |")
        lines.append("| --- | --- | ---: | ---: | ---: | ---: | ---: | --- |")
        engine = engines[0]
        for case, entries in by_case.items():
            row = entries[engine.name]
            lines.append(
                f"| {case} | {row['bestmove']} | {row['depth']} | {row['nodes']} | "
                f"{row['nps']} | {row['time_ms']} | {row['score']} | {row['pv']} |"
            )
        return "\n".join(lines) + "\n"

    left, right = engines[:2]
    lines.append(
        f"| Case | {left.name} Best | {right.name} Best | {left.name} Depth | {right.name} Depth | "
        f"{left.name} NPS | {right.name} NPS | NPS Ratio | {left.name} Nodes | {right.name} Nodes | "
        f"{left.name} Score | {right.name} Score |"
    )
    lines.append("| --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |")
    for case, entries in by_case.items():
        a = entries[left.name]
        b = entries[right.name]
        ratio = (float(a["nps"]) / float(b["nps"])) if int(b["nps"]) else 0.0
        lines.append(
            f"| {case} | {a['bestmove']} | {b['bestmove']} | {a['depth']} | {b['depth']} | "
            f"{a['nps']} | {b['nps']} | {ratio:.2f} | {a['nodes']} | {b['nodes']} | "
            f"{a['score']} | {b['score']} |"
        )
    return "\n".join(lines) + "\n"


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Run fixed-time or fixed-depth UCCI NPS probes.")
    parser.add_argument("--engine", action="append", required=True, type=parse_engine, help="NAME=PATH or PATH. Repeat to compare engines.")
    parser.add_argument("--fens", type=Path, default=Path("tools/benchmark_fens.txt"))
    parser.add_argument("--movetime", type=int, default=500, help="Movetime in milliseconds. Default: 500")
    parser.add_argument("--depth", type=int, help="Use fixed depth instead of movetime")
    parser.add_argument("--option", action="append", default=["Threads=1", "Hash=64"], help="UCCI option, e.g. Threads=1. Repeatable.")
    parser.add_argument("--json-out", type=Path)
    parser.add_argument("--markdown-out", type=Path)
    parser.add_argument("--timeout", type=float, default=30.0)
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    cases = parse_cases(args.fens)
    rows = [run_engine(engine, case, args) for case in cases for engine in args.engine]
    report = markdown(rows, args.engine)
    print(report, end="")
    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps({"rows": rows}, indent=2) + "\n")
    if args.markdown_out:
        args.markdown_out.parent.mkdir(parents=True, exist_ok=True)
        args.markdown_out.write_text(report)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
