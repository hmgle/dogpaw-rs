# Engine Strength Notes

This document describes how to reproduce strength checks for `dogpaw-rs`.
Checked-in reports should stay small and reproducible. Store raw games,
large logs, and generated summaries under `local/`, which is ignored by git.

The [September 10 search review follow-up](SEARCH_REVIEW_FOLLOWUP_ZH.md)
records the quiet-mate fix, SEE optimizations, and their validation results.

## Baseline Checks

Run these before comparing playing strength:

```bash
bash tools/download_nnue.sh
cargo test
uv run python tools/compare_search_suite.py
```

`compare_search_suite.py` builds the Rust benchmark example and compares the
fixed-depth best moves against a sibling `godogpaw-nnue` checkout. Set
`CHESS_X_ROOT` if the two repositories do not share the same parent directory.

Fixed-depth bestmove mismatches are useful debugging signals, but they are not
strength evidence by themselves. Symmetric openings and different move ordering
can produce harmless mismatches.

## NPS And Depth Probe

Use `tools/nps_probe.py` for quick fixed-time comparisons:

```bash
cargo build -p dogpaw-ucci --release
uv run python tools/nps_probe.py \
  --engine candidate=target/release/dogpaw-ucci \
  --movetime 500 \
  --json-out local/eval-reports/nps.json \
  --markdown-out local/eval-reports/nps.md
```

When comparing copied binaries or toolchains, record:

- `rustc -Vv`
- `cargo -Vv`
- engine commit IDs
- binary paths
- search limits and seeds

Prefer a fresh `CARGO_TARGET_DIR` for each build so stale release artifacts are
not reused accidentally.

## Arena Smoke Tests

For candidate-vs-baseline checks inside this repository:

```bash
bash scripts/ab_test.sh --baseline-ref HEAD --pairs 6 --movetime 100ms
```

For promising changes, rerun with a larger sample such as:

```bash
bash scripts/ab_test.sh --baseline-ref HEAD --pairs 24 --movetime 200ms
```

The wrapper writes artifacts under `local/ab-tests/`, including `report.md`,
`report.json`, `decision.json`, `decision.txt`, and `games.jsonl`.

Small arena samples are filters, not proof of Elo. Treat `accept`, `reject`, and
`inconclusive` decisions as triage signals until larger samples agree.

## Match Viewer

Build the browser demo and open `viewer.html` to inspect `games.jsonl` files:

```bash
bash tools/build_web_demo.sh
uv run python -m http.server 8000 -d web/dist
```

Generated match artifacts should remain under ignored `local/` directories.
