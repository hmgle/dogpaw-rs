# Changelog

All notable changes to this project are documented in this file.

## [Unreleased]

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

[Unreleased]: https://github.com/hmgle/dogpaw-rs/compare/v0.1.1...HEAD
[0.1.1]: https://github.com/hmgle/dogpaw-rs/compare/v0.1.0...v0.1.1
[0.1.0]: https://github.com/hmgle/dogpaw-rs/releases/tag/v0.1.0
