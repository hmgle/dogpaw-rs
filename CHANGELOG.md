# Changelog

All notable changes to this project are documented in this file.

## [Unreleased]

## [0.3.0] - 2026-12-05

- Measured strength vs `0.2.1` (`Hash=64`, `50ms/move`): `+361 Elo` across 54
  balanced games at `Threads=1` (`+42 =12 -0`, score `0.889`, LOS `100.0%`),
  `+157 Elo` across 26 games on `openings/strength-small.txt` (`+14 =9 -3`,
  undefeated on all 10 balanced openings), and `+20 =0 -0` at `Threads=2`;
  fixed-time throughput reaches `3.9x–4.5x` NPS on 1 thread and `8.8x–10.2x`
  NPS on 4 threads.

- Fix null-move pruning material gating to use the moving side's attacking
  material (`Rook`/`Cannon`/`Knight`) instead of pawn count; fix reverse
  futility pruning `improving` sign and pawn-hash correction history indexing.
- Exclude illegal pinned recaptures from SEE and check exchange king safety
  using only surviving enemy pieces, with broader make/unmake coverage.
- Stage losing captures after quiet moves with lazy TT-move ordering, lazy
  stable move selection, threshold-gated quiet threat checks, and cached SEE
  results across main search, ProbCut, and quiescence search.
- Optimize board and move-generation hot paths with bitboard piece iteration,
  pseudo-attack prefilters, pin/discovery-free legality bypasses, O(1) cached
  `side_in_check`, specialized king-attack after-move paths, and bitboard
  TT-move validation.
- Replace eager per-move NNUE accumulator copies with lazy dirty-stack
  propagation, 64-byte aligned weights/accumulators, and runtime-dispatched
  AVX2 SIMD inference (fused ClippedReLU + LUT NNZ scan, 2x-unrolled hidden1,
  in-register hidden2/output) with exact scalar fallback for Wasm/non-AVX2.
- Compact transposition-table entries to 16-byte lockless XOR-keyed entries
  (64-byte single-cache-line clusters, 2x capacity per MB), narrow search
  heuristics to `i16` thread-local tables with batched stop checks, and add
  Lazy SMP multi-threaded search scaling.
- Upgrade singular extensions to Stockfish-style `excluded_moves` verification,
  fail-soft TT/NMP cutoffs, internal iterative reduction (IIR), and
  Xiangqi-calibrated pruning/LMR; search quiet checks at deep quiescence leaves
  while preserving immediate mates beyond the eight-candidate recursive limit.
- Remove unused dependencies (`anyhow` in `dogpaw-engine`), dead code, and
  host-target Wasm manifest warnings.

## [0.2.1] - 2026-09-08

- Recompute SEE attackers after each exchange so disappearing cannon
  screens do not turn safe captures into apparent material losses.
- Recognize Xiangqi stalemate before transposition-table and static-score
  cutoffs, with a short-circuit legal-move check that avoids cloning history.
- Bound main and quiescence search by the available ply buffers and clamp
  explicit depth requests, resolving terminal positions before the limit.
- Preserve quiet checks when there are no captures and retain negative-SEE
  checking captures only when legal-evasion checks confirm immediate mate;
  stop searching quiet checks after a capture beta cutoff.
- Avoid NNUE diagnostic-string allocation on the search path and reuse
  already-computed accumulators while preserving public scores and traces.
- Seed the NNUE accumulator at the search root so browser searches spend
  their time on deeper incremental search instead of repeated full rebuilds;
  clarify that browser scores are reported from the engine's perspective.
- Reuse one prepared search root per parallel worker and share the seeded
  root across iterative deepening and aspiration retries instead of
  recloning and re-preparing it for every candidate move.
- Compose NNUE material blending, output scaling, and drawdown adjustment
  in one shared helper used by both search and trace evaluation.
- Skip the repetition, draw, and stalemate checks when negamax hands the
  same position to quiescence at depth exhaustion or razoring.
- Check in `tools/validate_equivalence.py` so behavior-preserving changes
  gate on fixed-depth equivalence from a fresh checkout.

## [0.2.0] - 2026-09-05

- Strengthen selective search: precomputed late move reduction table with the direct reduction formula, tightened LMR and quiescence hot paths, and conservative singular extensions.
- Improve tactical move ordering and drop the misleading check bonus so history and transposition-table scores stay trustworthy.
- Fix parallel root search result retention, cover partial parallel root search, and guard MultiPV reports against move drift.
- Add `scripts/compare_main.sh` for one-command A/B testing of the working tree against `main`; measured at +83 Elo over 0.1.1 across 38 games (score 0.618, LOS 95.9%).

## [0.1.1] - 2026-07-12

- Restore attacker-aware move ordering so selective search does not promote tactically unsafe high-value moves through history and transposition-table scores.
- Add regressions for the reported `b3g3` rook sacrifice and for NNUE incremental evaluation across long move histories.

## [0.1.0] - 2026-07-12

- Provide a native UCCI Xiangqi engine backed by Fairy-Stockfish NNUE weights.
- Provide a small Wasm interface and a GitHub Pages browser demo.
- Use search depth 16 as the browser demo default.
- Add legal move validation, replay controls, benchmarking, and strength-testing tools.
- Improve the search hot path, transposition-table access, and quiescence capture ordering.
- Add automated, checksum-protected release packages for Linux, Windows, and macOS.

[Unreleased]: https://github.com/hmgle/dogpaw-rs/compare/v0.3.0...HEAD
[0.3.0]: https://github.com/hmgle/dogpaw-rs/compare/v0.2.1...v0.3.0
[0.2.1]: https://github.com/hmgle/dogpaw-rs/compare/v0.2.0...v0.2.1
[0.2.0]: https://github.com/hmgle/dogpaw-rs/compare/v0.1.1...v0.2.0
[0.1.1]: https://github.com/hmgle/dogpaw-rs/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/hmgle/dogpaw-rs/releases/tag/v0.1.0
