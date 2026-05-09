# Browser Contract

`dogpaw-wasm` keeps the rules, legality checking, search, and NNUE handling in
Rust. The browser side owns rendering, click interaction, move selection, and
UI state.

## Install

The demo helper expects `wasm-bindgen` CLI `0.2.118`:

```bash
rustup target add wasm32-unknown-unknown
cargo install wasm-bindgen-cli --version 0.2.118 --locked
```

If you already installed a different version:

```bash
cargo install --force wasm-bindgen-cli --version 0.2.118 --locked
```

## Build The Demo

Use the helper script:

```bash
bash tools/build_web_demo.sh
```

That script will:

1. download and verify the Fairy-Stockfish Xiangqi NNUE network if needed
2. build `dogpaw-wasm` for `wasm32-unknown-unknown`
3. run `wasm-bindgen`
4. copy the NNUE sidecar into `web/dist`
5. generate `web/dist/xiangqi-c07e94a5c7cb.nnue.gz`
6. copy the static demo assets into `web/dist`

Then serve the output:

```bash
uv run python -m http.server 8000 -d web/dist
```

Open `http://127.0.0.1:8000`.

If `uv run` is inconvenient in a restricted shell, the equivalent fallback is:

```bash
python3 -m http.server 8000 -d web/dist
```

## Demo Files

Source files live in:

- `web/demo/index.html`
- `web/demo/app.js`
- `web/demo/viewer.html`
- `web/demo/viewer.js`
- `web/demo/sound.js`
- `web/demo/styles.css`

Generated output lands in:

- `web/dist/dogpaw_wasm.js`
- `web/dist/dogpaw_wasm_bg.wasm`
- `web/dist/xiangqi-c07e94a5c7cb.nnue`
- `web/dist/xiangqi-c07e94a5c7cb.nnue.gz`
- `web/dist/index.html`
- `web/dist/app.js`
- `web/dist/viewer.html`
- `web/dist/viewer.js`
- `web/dist/sound.js`
- `web/dist/styles.css`

## Match Viewer

The generated `viewer.html` page replays arena match artifacts without loading
Wasm or NNUE. It accepts the `games.jsonl` file written by `scripts/run_match.sh`
or `scripts/ab_test.sh`.

Use it from a served `web/dist` directory:

```bash
uv run python -m http.server 8000 -d web/dist
```

Then open:

```text
http://127.0.0.1:8000/viewer.html
```

The page supports:

- selecting a local `games.jsonl` file
- loading a same-origin or CORS-enabled `games.jsonl` URL
- choosing any game from the file
- stepping to the previous or next ply
- jumping to the opening or final position
- entering a ply number and pressing `定位`
- clicking a move in the move list to locate that position

For URL loading, the browser must be allowed to fetch the artifact. One simple
local setup is serving a parent directory that contains both this repository and
the artifact directory, then loading a same-origin path such as:

```text
/dogpaw-rs/local/ab-tests/<run>/games.jsonl
```

## API Shape

Exported class: `WasmEngine`

Important methods:

- `new_game(fen?)`
- `set_position(fen, moves[])`
- `legal_moves(fromSq?) -> Uint16Array`
- `play_move(rawMove) -> boolean`
- `undo_move() -> boolean`
- `search(depth?, movetimeMs?) -> Promise<object>`
- `analyze() -> object`
- `load_nnue(bytes)`
- `engine_status() -> object`
- `position() -> object`

`position()` returns a JS-friendly snapshot:

- `fen`
- `board`: 90-length array of FEN chars or `null`
- `sideToMove`: `"white"` or `"black"`
- `inCheck`
- `gameOver`
- `gameResult`: `"none" | "draw" | "win" | "lose"`
- `lastMoveFrom`
- `lastMoveTo`

## Move Encoding

Moves use the engine's compact `u16` layout:

- bits `0..=6`: destination square
- bits `7..=13`: origin square

Square numbering follows the engine's internal Xiangqi board layout:

- `a0 = 0`
- `b0 = 1`
- ...
- `i9 = 89`

The browser demo decodes those raw values in JS and uses them to highlight
legal targets and apply moves.

## NNUE Loading

Native builds load the default network from `DOGPAW_NNUE`, `assets/`, or the
current working directory. The Wasm build does not embed the network, so the
browser must fetch the network and call `load_nnue(...)` before search.

The demo uses this order:

1. fetch `xiangqi-c07e94a5c7cb.nnue.gz`
2. decompress it in the browser with `DecompressionStream("gzip")`
3. fall back to `xiangqi-c07e94a5c7cb.nnue` if the compressed file is missing or
   the browser does not support `DecompressionStream`

This keeps zero-config static hosting simple while cutting the NNUE download from
about `11.26 MB` to about `4.88 MB` in the generated demo build.

## Further Deployment Optimization

The Wasm payload is already small in this demo build, and the generated glue uses
`WebAssembly.instantiateStreaming(...)` when the server returns
`Content-Type: application/wasm`.

If you later deploy behind a configurable static server or CDN, the next step is
server-side content encoding rather than browser-side manual Wasm decompression:

- serve `.wasm` with `Content-Type: application/wasm`
- enable `Content-Encoding: br` or `gzip` for `.wasm`, `.js`, `.css`, and NNUE
- keep the browser on the normal `fetch` / streaming Wasm path
