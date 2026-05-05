#!/usr/bin/env python3
from __future__ import annotations

import os
import re
import subprocess
import sys
import tempfile
from dataclasses import dataclass
from pathlib import Path


THIS_REPO = Path(__file__).resolve().parents[1]
ROOT_DEFAULT = THIS_REPO.parent
INFO_RE = re.compile(
    r"^info depth (?P<depth>\d+) seldepth (?P<seldepth>\d+) multipv (?P<multipv>\d+) "
    r"score cp (?P<score>-?\d+) nodes (?P<nodes>\d+) nps (?P<nps>\d+) "
    r"hashfull (?P<hashfull>\d+) tthits (?P<tthits>\d+) qnodes (?P<qnodes>\d+) "
    r"betacuts (?P<betacuts>\d+) time (?P<time>\d+) pv(?P<pv>.*)$"
)


@dataclass
class SearchCase:
    name: str
    depth: int
    fen: str


@dataclass
class EngineResult:
    bestmove: str
    score: str
    nodes: str
    time_ms: str
    pv: str


def run(cmd: list[str], cwd: Path | None = None, stdin: str | None = None) -> str:
    proc = subprocess.run(
        cmd,
        cwd=cwd,
        input=stdin,
        text=True,
        capture_output=True,
        check=True,
    )
    return proc.stdout


def parse_suite(path: Path) -> list[SearchCase]:
    cases: list[SearchCase] = []
    for raw_line in path.read_text().splitlines():
        line = raw_line.strip()
        if not line or line.startswith("#"):
            continue
        name, depth, fen = line.split("|", 2)
        cases.append(SearchCase(name=name, depth=int(depth), fen=fen))
    return cases


def parse_key_value_output(output: str) -> dict[str, str]:
    parsed: dict[str, str] = {}
    for line in output.splitlines():
        if "=" not in line:
            continue
        key, value = line.split("=", 1)
        parsed[key.strip()] = value.strip()
    return parsed


def rust_result(rust_repo: Path, case: SearchCase) -> EngineResult:
    output = run(
        [
            str(rust_repo / "target" / "release" / "examples" / "bench"),
            "search",
            case.fen,
            str(case.depth),
            "1",
            "cold",
        ]
    )
    parsed = parse_key_value_output(output)
    return EngineResult(
        bestmove=parsed.get("bestmove", ""),
        score=parsed.get("score", ""),
        nodes=parsed.get("nodes", ""),
        time_ms=parsed.get("time_ms", ""),
        pv=parsed.get("pv", ""),
    )


def go_result(go_binary: Path, case: SearchCase) -> EngineResult:
    proc = subprocess.Popen(
        [str(go_binary)],
        stdin=subprocess.PIPE,
        stdout=subprocess.PIPE,
        stderr=subprocess.PIPE,
        text=True,
        bufsize=1,
    )
    assert proc.stdin is not None
    assert proc.stdout is not None

    proc.stdin.write(f"position fen {case.fen}\n")
    proc.stdin.write(f"go depth {case.depth}\n")
    proc.stdin.flush()

    lines: list[str] = []
    while True:
        line = proc.stdout.readline()
        if not line:
            break
        lines.append(line.rstrip("\n"))
        if line.startswith("bestmove "):
            break

    proc.stdin.write("quit\n")
    proc.stdin.flush()
    proc.stdin.close()
    proc.wait(timeout=5)

    bestmove = ""
    score = ""
    nodes = ""
    time_ms = ""
    pv = ""
    for line in lines:
        line = line.strip()
        if line.startswith("bestmove "):
            bestmove = line.split()[1]
            continue
        match = INFO_RE.match(line)
        if match:
            score = match.group("score")
            nodes = match.group("nodes")
            time_ms = match.group("time")
            pv = match.group("pv").strip()
    return EngineResult(
        bestmove=bestmove,
        score=score,
        nodes=nodes,
        time_ms=time_ms,
        pv=pv,
    )


def build_binaries(root: Path) -> tuple[Path, Path]:
    rust_repo = THIS_REPO
    go_repo = root / "godogpaw-nnue"
    run(
        ["cargo", "build", "-p", "dogpaw-engine", "--example", "bench", "--release"],
        cwd=rust_repo,
    )
    tmp_dir = Path(tempfile.gettempdir()) / "dogpaw-suite"
    tmp_dir.mkdir(parents=True, exist_ok=True)
    go_binary = tmp_dir / "godogpaw-ucci"
    run(["go", "build", "-o", str(go_binary), "."], cwd=go_repo)
    return rust_repo, go_binary


def print_markdown(cases: list[SearchCase], rust: dict[str, EngineResult], go: dict[str, EngineResult]) -> None:
    print("| Case | Depth | Rust Best | Go Best | Match | Rust Score | Go Score | Rust Nodes | Go Nodes | Rust Time ms | Go Time ms |")
    print("| --- | ---: | --- | --- | --- | ---: | ---: | ---: | ---: | ---: | ---: |")
    matches = 0
    for case in cases:
        rr = rust[case.name]
        gr = go[case.name]
        match = rr.bestmove == gr.bestmove and rr.bestmove != ""
        if match:
            matches += 1
        print(
            f"| {case.name} | {case.depth} | {rr.bestmove} | {gr.bestmove} | "
            f"{'yes' if match else 'no'} | {rr.score} | {gr.score} | {rr.nodes} | {gr.nodes} | {rr.time_ms} | {gr.time_ms} |"
        )
    print()
    print(f"bestmove_matches={matches}/{len(cases)}")


def main() -> int:
    root = Path(os.environ.get("CHESS_X_ROOT", str(ROOT_DEFAULT)))
    suite = Path(sys.argv[1]) if len(sys.argv) > 1 else THIS_REPO / "tools" / "search_suite.txt"
    cases = parse_suite(suite)
    rust_repo, go_binary = build_binaries(root)

    rust_results = {case.name: rust_result(rust_repo, case) for case in cases}
    go_results = {case.name: go_result(go_binary, case) for case in cases}
    print_markdown(cases, rust_results, go_results)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
