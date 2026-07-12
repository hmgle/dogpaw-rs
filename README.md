# dogpaw-rs

`dogpaw-rs` is a Rust rewrite of the `godogpaw-nnue` Xiangqi engine.

The repository is organized as a Cargo workspace:

- `crates/dogpaw-engine`: board model, move generation, NNUE, search, options
- `crates/dogpaw-ucci`: native UCCI binary
- `crates/dogpaw-wasm`: minimal `wasm-bindgen` wrapper around the engine

## License

This project is licensed under GPL-3.0-or-later.

The default Xiangqi NNUE network is downloaded from
[`fairy-stockfish/Fairy-Stockfish-NNUE`](https://github.com/fairy-stockfish/Fairy-Stockfish-NNUE)
when needed. Fairy-Stockfish is GPLv3 software, and the NNUE repository is also
published with a GPL-3.0 license. See `NOTICE` for attribution and checksum
details.

## Goals

- Keep UCCI compatibility for native integrations
- Reuse Fairy Stockfish Xiangqi NNUE weights
- Use a Rust-first architecture instead of mirroring the Go code structure
- Keep the Wasm surface small so the browser-side JS wrapper can stay lean

## Build

Native UCCI binary:

```bash
cargo build -p dogpaw-ucci --release
```

Run tests:

```bash
bash tools/download_nnue.sh
cargo test
```

Build the Wasm wrapper once the target is installed:

```bash
rustup target add wasm32-unknown-unknown
cargo build -p dogpaw-wasm --target wasm32-unknown-unknown --release
```

Install a matching `wasm-bindgen` CLI and build the browser demo:

```bash
cargo install wasm-bindgen-cli --version 0.2.118 --locked
bash tools/build_web_demo.sh
uv run python -m http.server 8000 -d web/dist
# fallback:
# python3 -m http.server 8000 -d web/dist
```

Current release-size snapshot on this machine:

- `target/wasm32-unknown-unknown/release/dogpaw_wasm.wasm`: about `554 KiB`
- gzip size: about `141 KiB`

The Fairy-Stockfish Xiangqi network is not committed. Download it locally with:

```bash
bash tools/download_nnue.sh
```

This writes `assets/xiangqi-c07e94a5c7cb.nnue`, which is ignored by git. Native
builds load the default network from `DOGPAW_NNUE`, `assets/`, or the current
working directory.

## Releases

Pushing a semantic-version tag such as `v0.1.0` automatically builds a GitHub
Release with ready-to-run packages for Linux x86_64, Windows x86_64, and
universal macOS (Intel and Apple Silicon). The packages include the verified
NNUE network and a `SHA256SUMS` file is published alongside them.

See `docs/RELEASING.md` for the release checklist and tagging process.

## GitHub Pages

The repository includes a Pages workflow at `.github/workflows/pages.yml`. It
builds the Wasm demo, downloads and verifies the NNUE network, writes
`web/dist`, and deploys that directory to GitHub Pages.

In GitHub, set **Settings -> Pages -> Build and deployment -> Source** to
**GitHub Actions**.

See `web/README.md` for the minimal browser-side contract.

## Benchmarking

Quick engine-side benchmark:

```bash
cargo run -p dogpaw-engine --example bench --release -- search
```

Cross-check the current Rust engine against the Go baseline in the sibling
workspace layout used on this machine:

```bash
bash tools/compare_bench.sh
```

Search-behavior comparison suite:

```bash
uv run python tools/compare_search_suite.py
```

Fixed-time NPS/depth probe for one or more UCCI engines:

```bash
cargo build -p dogpaw-ucci --release
uv run python tools/nps_probe.py \
  --engine dogpaw-rs=target/release/dogpaw-ucci \
  --movetime 500 \
  --json-out local/eval-reports/nps.json \
  --markdown-out local/eval-reports/nps.md
```

To compare two engines, repeat `--engine` with `NAME=PATH`:

```bash
uv run python tools/nps_probe.py \
  --engine candidate=local/eval-engines/dogpaw-candidate \
  --engine baseline=local/eval-engines/dogpaw-baseline \
  --movetime 500
```

Summarize an existing arena or A/B match artifact directory:

```bash
uv run python tools/summarize_match.py local/matches/<match-dir>
```

Useful output files can be written alongside the match artifacts:

```bash
uv run python tools/summarize_match.py local/matches/<match-dir> \
  --json-out local/matches/<match-dir>/report.json \
  --markdown-out local/matches/<match-dir>/report.md \
  --decision-out local/matches/<match-dir>/decision.txt
```

Short arena match testing against another UCCI engine:

```bash
cargo build -p dogpaw-ucci --release
(
  cd ../godogpaw-nnue
  go build -o /tmp/godogpaw-ucci .
)

bash scripts/run_match.sh \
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
```

`scripts/run_match.sh` is a repository-local wrapper around the Go arena runner
in `godogpaw-nnue/cmd/arena`. It resolves that repo from `DOGPAW_ARENA_REPO`,
then `CHESS_X_ROOT/godogpaw-nnue`, then `../godogpaw-nnue`, and stores Go
build/module caches under `local/.cache/`. If `-out-dir` is omitted, the
wrapper writes match artifacts under `local/matches/`.

All other arguments are passed through directly to the arena runner, so you can
reuse the same flags you already use with the Go-side wrapper.

For candidate-vs-baseline acceptance tests inside this repo, use the higher
level wrapper:

```bash
bash scripts/ab_test.sh
```

By default this:
- builds the candidate from the current working tree
- builds the baseline from `HEAD` in a temporary git worktree
- runs a short match with `pairs=6`, `movetime=100ms`, `Threads=1`, `Hash=64`
- uses `openings/regression-template.txt`
- writes artifacts under `local/ab-tests/`
- writes `report.json`, `report.md`, `decision.json`, and `decision.txt` with an `accept`, `reject`, or `inconclusive` recommendation

Example with a longer sample and an older baseline:

```bash
bash scripts/ab_test.sh \
  --baseline-ref HEAD~1 \
  --pairs 12 \
  --movetime 200ms
```

Recommended strength workflow for search changes:

1. Run `cargo test`.
2. Run `uv run python tools/compare_search_suite.py` to catch deterministic search regressions.
3. Run `uv run python tools/nps_probe.py --engine candidate=target/release/dogpaw-ucci --movetime 500` to check fixed-time depth/NPS.
4. Run `bash scripts/ab_test.sh --baseline-ref HEAD --pairs 6 --movetime 100ms` as a smoke arena.
5. For candidate changes that pass the smoke arena, rerun with more pairs and longer movetime, for example `--pairs 24 --movetime 200ms`.
6. Inspect the generated `report.md` before deciding whether to keep the change.

When comparing strength across machines, Rust toolchains, or copied binaries,
record `rustc -Vv`, `cargo -Vv`, engine commit IDs, binary paths, and the seed.
Prefer fresh builds into a new `CARGO_TARGET_DIR` so old release artifacts are
not reused accidentally:

```bash
CARGO_TARGET_DIR=/tmp/dogpaw-candidate-rust195 \
  rustup run 1.95.0 cargo build -p dogpaw-ucci --release
```

Short `pairs=10` runs are useful for quick checks, but they are seed-sensitive.
For toolchain or platform comparisons, run several seeds and aggregate the
result before drawing conclusions.
