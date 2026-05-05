#!/usr/bin/env python3
from __future__ import annotations

import argparse
import json
import math
from collections import Counter, defaultdict
from dataclasses import dataclass
from pathlib import Path
from typing import Any


@dataclass(frozen=True)
class Score:
    wins: int
    draws: int
    losses: int

    @property
    def games(self) -> int:
        return self.wins + self.draws + self.losses

    @property
    def points(self) -> float:
        return self.wins + 0.5 * self.draws

    @property
    def rate(self) -> float:
        return self.points / self.games if self.games else 0.0

    @property
    def text(self) -> str:
        return f"+{self.wins} ={self.draws} -{self.losses}"


def load_json(path: Path) -> dict[str, Any]:
    return json.loads(path.read_text())


def score_from_summary(summary: dict[str, Any]) -> Score:
    total = summary.get("total", {})
    return Score(
        wins=int(total.get("wins", 0)),
        draws=int(total.get("draws", 0)),
        losses=int(total.get("losses", 0)),
    )


def normal_approx_ci(score: Score, confidence: float = 0.95) -> tuple[float, float]:
    if score.games == 0:
        return 0.0, 0.0
    z = 1.959963984540054 if confidence == 0.95 else 1.0
    # Treat each game score as Bernoulli-ish for a conservative quick CI.
    p = score.rate
    se = math.sqrt(max(p * (1.0 - p), 0.0) / score.games)
    return max(0.0, p - z * se), min(1.0, p + z * se)


def summarize_games(games_path: Path) -> dict[str, Any]:
    if not games_path.exists():
        return {}

    by_opening: dict[str, Counter[str]] = defaultdict(Counter)
    reasons: Counter[str] = Counter()
    plies: list[int] = []
    elapsed: list[int] = []

    with games_path.open() as handle:
        for raw_line in handle:
            line = raw_line.strip()
            if not line:
                continue
            game = json.loads(line)
            opening = game.get("opening", "<unknown>")
            outcome = game.get("outcome_a", "unknown")
            by_opening[opening][outcome] += 1
            reasons[game.get("reason", "unknown")] += 1
            if "plies" in game:
                plies.append(int(game["plies"]))
            if "elapsed_ms" in game:
                elapsed.append(int(game["elapsed_ms"]))

    opening_rows = []
    for opening, counts in sorted(by_opening.items()):
        score = Score(
            wins=counts.get("win", 0),
            draws=counts.get("draw", 0),
            losses=counts.get("loss", 0),
        )
        opening_rows.append(
            {
                "opening": opening,
                "games": score.games,
                "result": score.text,
                "score": score.rate,
            }
        )

    return {
        "by_opening": opening_rows,
        "reasons": dict(sorted(reasons.items())),
        "avg_plies": sum(plies) / len(plies) if plies else None,
        "avg_elapsed_ms": sum(elapsed) / len(elapsed) if elapsed else None,
    }


def decision_for(score: Score, los: float, args: argparse.Namespace) -> tuple[str, str]:
    if score.rate >= args.accept_score and los >= args.accept_los:
        return (
            "accept",
            f"score {score.rate:.3f} >= {args.accept_score:.3f} and LOS {los:.3f} >= {args.accept_los:.3f}",
        )
    if score.rate <= args.reject_score and los <= args.reject_los:
        return (
            "reject",
            f"score {score.rate:.3f} <= {args.reject_score:.3f} and LOS {los:.3f} <= {args.reject_los:.3f}",
        )
    return "inconclusive", f"score {score.rate:.3f}, LOS {los:.3f} are between thresholds"


def markdown_report(payload: dict[str, Any]) -> str:
    summary = payload["summary"]
    score = payload["score"]
    ci = payload["score_ci95"]
    elo = payload["elo"]
    lines = [
        f"# Match Summary: {summary.get('engine_a', 'engine-a')} vs {summary.get('engine_b', 'engine-b')}",
        "",
        f"- Decision: `{payload['decision']}` — {payload['rationale']}",
        f"- Games: `{score['games']}`",
        f"- Result for engine A: `{score['result']}`",
        f"- Score: `{score['rate']:.3f}` (approx 95% CI `{ci['low']:.3f}..{ci['high']:.3f}`)",
    ]
    if elo.get("available"):
        lines.append(
            f"- Elo: `{elo.get('elo', 0.0):.1f}` "
            f"(`{elo.get('low95', 0.0):.1f}..{elo.get('high95', 0.0):.1f}`), "
            f"LOS `{elo.get('los', 0.5):.3f}`"
        )
    else:
        lines.append(f"- LOS: `{payload['los']:.3f}`")

    games = payload.get("games", {})
    if games.get("avg_plies") is not None:
        lines.append(f"- Average plies: `{games['avg_plies']:.1f}`")
    if games.get("avg_elapsed_ms") is not None:
        lines.append(f"- Average game time: `{games['avg_elapsed_ms']:.0f} ms`")
    lines.append("")

    reasons = games.get("reasons") or {}
    if reasons:
        lines.append("## Termination Reasons")
        lines.append("")
        for reason, count in reasons.items():
            lines.append(f"- `{reason}`: {count}")
        lines.append("")

    by_opening = games.get("by_opening") or []
    if by_opening:
        lines.append("## By Opening")
        lines.append("")
        lines.append("| Opening | Games | Result | Score |")
        lines.append("| --- | ---: | --- | ---: |")
        for row in by_opening:
            opening = str(row["opening"]).replace("|", "\\|")
            lines.append(
                f"| {opening} | {row['games']} | `{row['result']}` | {row['score']:.3f} |"
            )
        lines.append("")

    lines.append("## Inputs")
    lines.append("")
    lines.append(f"- Summary JSON: `{payload['summary_path']}`")
    if payload.get("games_path"):
        lines.append(f"- Games JSONL: `{payload['games_path']}`")
    if payload.get("manifest_path"):
        lines.append(f"- Manifest JSON: `{payload['manifest_path']}`")
    return "\n".join(lines) + "\n"


def parse_args() -> argparse.Namespace:
    parser = argparse.ArgumentParser(description="Summarize dogpaw arena match artifacts.")
    parser.add_argument("path", type=Path, help="Match artifact directory or summary.json path")
    parser.add_argument("--json-out", type=Path, help="Write machine-readable report JSON")
    parser.add_argument("--markdown-out", type=Path, help="Write Markdown report")
    parser.add_argument("--decision-out", type=Path, help="Write one-line decision text")
    parser.add_argument("--accept-score", type=float, default=0.55)
    parser.add_argument("--accept-los", type=float, default=0.70)
    parser.add_argument("--reject-score", type=float, default=0.45)
    parser.add_argument("--reject-los", type=float, default=0.30)
    return parser.parse_args()


def main() -> int:
    args = parse_args()
    input_path = args.path
    match_dir = input_path if input_path.is_dir() else input_path.parent
    summary_path = match_dir / "summary.json" if input_path.is_dir() else input_path
    games_path = match_dir / "games.jsonl"
    manifest_path = match_dir / "manifest.json"

    summary = load_json(summary_path)
    score = score_from_summary(summary)
    ci_low, ci_high = normal_approx_ci(score)
    elo = summary.get("elo", {})
    los = float(elo.get("los", 0.5)) if elo.get("available", False) else 0.5
    if not elo.get("available", False):
        if score.rate > 0.5:
            los = 1.0
        elif score.rate < 0.5:
            los = 0.0

    decision, rationale = decision_for(score, los, args)
    payload = {
        "decision": decision,
        "rationale": rationale,
        "summary_path": str(summary_path),
        "games_path": str(games_path) if games_path.exists() else None,
        "manifest_path": str(manifest_path) if manifest_path.exists() else None,
        "thresholds": {
            "accept_score": args.accept_score,
            "accept_los": args.accept_los,
            "reject_score": args.reject_score,
            "reject_los": args.reject_los,
        },
        "summary": summary,
        "score": {
            "games": score.games,
            "wins": score.wins,
            "draws": score.draws,
            "losses": score.losses,
            "result": score.text,
            "rate": score.rate,
        },
        "score_ci95": {"low": ci_low, "high": ci_high},
        "elo": elo,
        "los": los,
        "games": summarize_games(games_path),
    }

    text = markdown_report(payload)
    print(text, end="")

    if args.json_out:
        args.json_out.parent.mkdir(parents=True, exist_ok=True)
        args.json_out.write_text(json.dumps(payload, indent=2) + "\n")
    if args.markdown_out:
        args.markdown_out.parent.mkdir(parents=True, exist_ok=True)
        args.markdown_out.write_text(text)
    if args.decision_out:
        args.decision_out.parent.mkdir(parents=True, exist_ok=True)
        args.decision_out.write_text(f"{decision}: {rationale}\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
