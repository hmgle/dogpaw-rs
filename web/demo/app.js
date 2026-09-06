import init, { WasmEngine } from "./dogpaw_wasm.js";
import { bindSoundUnlock, sound, syncSoundToggleButton, toggleSound } from "./sound.js";

const FILES = 9;
const RANKS = 10;
const MIN_PIECE_SIZE = 34;
const MAX_PIECE_SIZE = 142;
const BOARD_WIDTH_PER_PIECE = 6.8;
const BOARD_GRID_INSET_PER_PIECE = 1.1;
const MAX_PIECE_GRID_FILL = 0.92;
const START_FEN = "rnbakabnr/9/1c5c1/p1p1p1p1p/9/9/P1P1P1P1P/1C5C1/9/RNBAKABNR w - - 0 1";
const NNUE_FILE = "./xiangqi-c07e94a5c7cb.nnue";
const COMPRESSED_NNUE_FILE = `${NNUE_FILE}.gz`;

const PIECE_GLYPHS = {
  R: "俥",
  N: "傌",
  B: "相",
  A: "仕",
  K: "帥",
  C: "炮",
  P: "兵",
  r: "車",
  n: "馬",
  b: "象",
  a: "士",
  k: "將",
  c: "砲",
  p: "卒",
};

const PIECE_NAMES = {
  R: "红车",
  N: "红马",
  B: "红相",
  A: "红仕",
  K: "红帅",
  C: "红炮",
  P: "红兵",
  r: "黑车",
  n: "黑马",
  b: "黑象",
  a: "黑士",
  k: "黑将",
  c: "黑炮",
  p: "黑卒",
};

const refs = {
  board: document.getElementById("board"),
  turnBanner: document.getElementById("turn-banner"),
  readyPill: document.getElementById("ready-pill"),
  sideSelect: document.getElementById("side-select"),
  searchModeInput: document.getElementById("search-mode-input"),
  depthInput: document.getElementById("depth-input"),
  movetimeInput: document.getElementById("movetime-input"),
  newGameBtn: document.getElementById("new-game-btn"),
  undoBtn: document.getElementById("undo-btn"),
  engineMoveBtn: document.getElementById("engine-move-btn"),
  loadFenBtn: document.getElementById("load-fen-btn"),
  fenInput: document.getElementById("fen-input"),
  sideToMove: document.getElementById("side-to-move"),
  lastMove: document.getElementById("last-move"),
  gameResult: document.getElementById("game-result"),
  currentFen: document.getElementById("current-fen"),
  bestMove: document.getElementById("best-move"),
  score: document.getElementById("score"),
  depth: document.getElementById("depth"),
  nodes: document.getElementById("nodes"),
  timeMs: document.getElementById("time-ms"),
  statusLog: document.getElementById("status-log"),
  flipBtn: document.getElementById("flip-btn"),
  soundToggleBtn: document.getElementById("sound-toggle-btn"),
  settingsToggleBtn: document.getElementById("settings-toggle-btn"),
  settingsDrawer: document.getElementById("settings-drawer"),
};

const state = {
  engine: null,
  engineStatus: null,
  ready: false,
  isThinking: false,
  humanSide: refs.sideSelect.value,
  position: null,
  searchReport: null,
  selectedSquare: null,
  legalTargets: new Map(),
  boardFlipped: false,
  lastError: "",
  operationId: 0,
};

if (typeof ResizeObserver === "function") {
  new ResizeObserver(() => {
    syncBoardPieceSize(refs.board);
  }).observe(refs.board);
} else {
  window.addEventListener("resize", () => syncBoardPieceSize(refs.board));
}

bindAction(refs.newGameBtn, async () => {
  await startFromFen(START_FEN);
});

bindAction(refs.loadFenBtn, async () => {
  await startFromFen(refs.fenInput.value);
});

bindAction(refs.undoBtn, () => {
  undoFullTurn();
});

bindAction(refs.engineMoveBtn, async () => {
  await requestEngineMove();
});

bindSoundUnlock();

refs.sideSelect.addEventListener("change", () => {
  state.humanSide = refs.sideSelect.value;
  state.boardFlipped = false;
  Promise.resolve(startFromFen(refs.fenInput.value)).catch(handleError);
});

refs.searchModeInput.addEventListener("change", () => {
  updateSearchLimitControls();
});
updateSearchLimitControls();

refs.flipBtn.addEventListener("click", () => {
  state.boardFlipped = !state.boardFlipped;
  render();
});

refs.soundToggleBtn.addEventListener("click", () => {
  toggleSound(refs.soundToggleBtn);
});
syncSoundToggleButton(refs.soundToggleBtn);

refs.settingsToggleBtn.addEventListener("click", () => {
  const collapsed = refs.settingsDrawer.classList.toggle("collapsed");
  refs.settingsToggleBtn.setAttribute("aria-expanded", String(!collapsed));
  localStorage.setItem("xiangqi-panels-open", collapsed ? "no" : "yes");
});
if (localStorage.getItem("xiangqi-panels-open") === "yes") {
  refs.settingsDrawer.classList.remove("collapsed");
  refs.settingsToggleBtn.setAttribute("aria-expanded", "true");
}

async function boot() {
  try {
    appendLog("初始化 wasm...");
    await init();
    state.engine = new WasmEngine();

    const { bytes, source } = await loadNnueBytes();
    appendLog(`加载 NNUE: ${source}`);
    state.engine.load_nnue(bytes);
    state.engineStatus = state.engine.engine_status();
    if (!state.engineStatus?.loaded) {
      throw new Error(state.engineStatus?.error || "NNUE 未成功加载");
    }

    state.ready = true;
    appendLog("NNUE 已加载，开始新对局。");
    await startFromFen(refs.fenInput.value);
  } catch (error) {
    handleError(error);
  }
}

async function loadNnueBytes() {
  if (typeof DecompressionStream === "function") {
    try {
      appendLog(`下载压缩 NNUE: ${COMPRESSED_NNUE_FILE}`);
      const response = await fetch(COMPRESSED_NNUE_FILE);
      if (!response.ok) {
        throw new Error(`HTTP ${response.status}`);
      }
      if (!response.body) {
        throw new Error("响应不支持流式读取");
      }

      const stream = response.body.pipeThrough(new DecompressionStream("gzip"));
      const buffer = await new Response(stream).arrayBuffer();
      appendLog("已完成 gzip 解压。");
      return {
        bytes: new Uint8Array(buffer),
        source: COMPRESSED_NNUE_FILE,
      };
    } catch (error) {
      const message = error instanceof Error ? error.message : String(error);
      const canFallbackToRaw =
        /HTTP 404/.test(message) || message === "响应不支持流式读取";
      if (!canFallbackToRaw) {
        throw new Error(`解压 NNUE 失败: ${message}`);
      }
      appendLog(`压缩 NNUE 不可用，回退原始文件: ${message}`);
    }
  } else {
    appendLog("当前浏览器不支持 DecompressionStream，回退原始 NNUE。");
  }

  appendLog(`下载原始 NNUE: ${NNUE_FILE}`);
  const response = await fetch(NNUE_FILE);
  if (!response.ok) {
    throw new Error(`加载 NNUE 失败: HTTP ${response.status}`);
  }

  return {
    bytes: new Uint8Array(await response.arrayBuffer()),
    source: NNUE_FILE,
  };
}

async function startFromFen(fenInput) {
  if (!state.engine) {
    return;
  }

  const opId = bumpOperation();
  const fen = normalizeFen(fenInput);
  resetTransientState();
  state.searchReport = null;
  state.isThinking = false;

  state.engine.new_game(fen);
  refreshPosition();
  render();
  appendLog(`载入局面: ${state.position.fen}`);

  await maybeEngineMove(opId);
}

function undoFullTurn() {
  if (!state.ready || state.isThinking || !state.engine) {
    return;
  }

  bumpOperation();
  resetTransientState();

  const didUndo = state.engine.undo_move();
  if (!didUndo) {
    appendLog("没有可悔的棋。");
    render();
    return;
  }

  refreshPosition();
  if (
    state.position &&
    state.position.sideToMove !== state.humanSide &&
    state.position.lastMoveFrom !== null
  ) {
    state.engine.undo_move();
    refreshPosition();
  }

  state.searchReport = null;
  appendLog("已悔棋。");
  render();
}

async function requestEngineMove() {
  if (!state.ready || state.isThinking || !state.position || state.position.gameOver) {
    return;
  }
  await runEngineMove("手动请求引擎落子。", state.operationId);
}

async function maybeEngineMove(opId) {
  if (!state.ready || !state.position || state.position.gameOver) {
    render();
    return;
  }
  if (opId !== state.operationId) {
    return;
  }
  if (state.position.sideToMove === state.humanSide) {
    render();
    return;
  }
  await runEngineMove("轮到引擎。", opId);
}

async function runEngineMove(reason, opId) {
  if (!state.engine || !state.position || state.position.gameOver || opId !== state.operationId) {
    return;
  }

  state.isThinking = true;
  resetTransientState();
  render();
  appendLog(reason);
  await nextFrame();

  if (opId !== state.operationId || !state.engine) {
    state.isThinking = false;
    render();
    return;
  }

  let renderedMove = false;
  try {
    const { depth, movetimeMs } = readSearchLimits();
    const report = await state.engine.search(depth, movetimeMs);

    if (opId !== state.operationId) {
      return;
    }

    state.searchReport = report;
    const decoded = decodeMove(report.bestMove);
    const wasCapture = Boolean(state.position.board[decoded.to]);
    const accepted = state.engine.play_move(report.bestMove);
    if (!accepted) {
      throw new Error(`引擎返回了非法着法: ${report.bestMoveUci}`);
    }

    refreshPosition();
    const soundType = state.position.inCheck ? "check" : wasCapture ? "capture" : "move";
    appendLog(
      `引擎走子 ${report.bestMoveUci}，深度 ${report.depth}，分数（引擎视角） ${report.score}，用时 ${report.timeMs}ms。`,
    );
    state.isThinking = false;
    render();
    renderedMove = true;
    await nextFrame();
    if (opId === state.operationId) {
      sound.play(soundType);
    }
  } finally {
    if (opId === state.operationId && !renderedMove) {
      state.isThinking = false;
      render();
    }
  }
}

function refreshPosition() {
  if (!state.engine) {
    return;
  }
  state.position = state.engine.position();
  refs.fenInput.value = state.position.fen;
}

function render() {
  renderBoard();
  renderStatus();
}

function renderBoard() {
  syncBoardPieceSize(refs.board);

  if (!state.position) {
    refs.board.innerHTML = `${boardSvgMarkup()}<div class="board-overlay"></div>`;
    return;
  }

  const viewportX = window.scrollX;
  const viewportY = window.scrollY;
  const checkSquare = findCheckedKingSquare(state.position);
  const squares = orientedSquares();
  const canInteract = state.ready && !state.isThinking && !state.position.gameOver;

  refs.board.innerHTML = `
    ${boardSvgMarkup()}
    <div class="board-overlay">
      ${squares
        .map((square) => {
          const piece = state.position.board[square];
          const { x, y } = displayPercent(square);
          const isSelected = state.selectedSquare === square;
          const isTarget = state.legalTargets.has(square);
          const isLastMove =
            state.position.lastMoveFrom === square || state.position.lastMoveTo === square;
          const isCheckKing = checkSquare === square;
          const isHumanTurn = state.position.sideToMove === state.humanSide;
          const selectable = canInteract && isHumanTurn && isHumanPiece(piece);
          const classes = [
            "board-spot",
            piece ? "occupied" : "",
            selectable ? "selectable" : "",
            isSelected ? "selected" : "",
            isTarget ? "target" : "",
            isLastMove ? "last-move" : "",
            isCheckKing ? "check-king" : "",
          ]
            .filter(Boolean)
            .join(" ");
          const pieceMarkup = piece
            ? `<span class="piece ${pieceTone(piece)}" aria-hidden="true">${PIECE_GLYPHS[piece]}</span>`
            : "";

          return `
            <button
              type="button"
              class="${classes}"
              data-square="${square}"
              style="left:${x}%; top:${y}%;"
              aria-label="${PIECE_NAMES[piece] ?? "空点"} ${squareToCoord(square)}"
              ${canInteract ? "" : "disabled"}
            >
              ${pieceMarkup}
            </button>
          `;
        })
        .join("")}
    </div>
  `;

  refs.board.querySelectorAll("[data-square]").forEach((button) => {
    button.addEventListener("mousedown", (event) => {
      event.preventDefault();
    });
    button.addEventListener("click", () => {
      Promise.resolve(handleSquareClick(Number(button.dataset.square))).catch(handleError);
    });
  });

  if (window.scrollX !== viewportX || window.scrollY !== viewportY) {
    window.scrollTo(viewportX, viewportY);
  }
}

function renderStatus() {
  const nnueReady = Boolean(state.engineStatus?.loaded);
  refs.readyPill.className = state.isThinking ? "turn-pill thinking" : nnueReady ? "turn-pill ready" : "turn-pill";
  refs.readyPill.textContent = state.isThinking
    ? "引擎思考中"
    : nnueReady
      ? "Wasm 与 NNUE 已就绪"
      : "Wasm 未加载";

  if (!state.position) {
    refs.turnBanner.textContent = state.lastError || "等待初始化...";
    setControlsDisabled(true);
    return;
  }

  refs.turnBanner.textContent = buildTurnBanner();
  refs.sideToMove.textContent = describeSide(state.position.sideToMove);
  refs.lastMove.textContent = renderLastMove();
  refs.gameResult.textContent = renderGameResult();
  refs.currentFen.textContent = state.position.fen;

  refs.bestMove.textContent = state.searchReport?.bestMoveUci ?? "-";
  refs.score.textContent = state.searchReport ? String(state.searchReport.score) : "-";
  refs.depth.textContent = state.searchReport
    ? `${state.searchReport.depth} / sel ${state.searchReport.selDepth}`
    : "-";
  refs.nodes.textContent = state.searchReport
    ? `${formatNumber(state.searchReport.nodes)}（${formatNumber(state.searchReport.nps)}/s）`
    : "-";
  refs.timeMs.textContent = state.searchReport ? `${state.searchReport.timeMs} ms` : "-";

  setControlsDisabled(!state.ready || state.isThinking);
  refs.undoBtn.disabled = refs.undoBtn.disabled || state.position.lastMoveFrom === null;
  refs.engineMoveBtn.disabled = refs.engineMoveBtn.disabled || state.position.gameOver;
}

async function handleSquareClick(square) {
  if (sound.enabled) void sound.unlock();

  if (!state.ready || state.isThinking || !state.position || state.position.gameOver) {
    return;
  }

  if (state.position.sideToMove !== state.humanSide) {
    appendLog("当前不是你的回合。");
    return;
  }

  if (state.selectedSquare !== null && state.legalTargets.has(square)) {
    const rawMove = state.legalTargets.get(square);
    const wasCapture = Boolean(state.position.board[square]);
    const accepted = state.engine.play_move(rawMove);
    if (!accepted) {
      throw new Error(`浏览器尝试执行非法着法: ${rawMove}`);
    }

    resetTransientState();
    refreshPosition();
    sound.play(state.position.inCheck ? "check" : wasCapture ? "capture" : "move");
    appendLog(`你走了 ${decodeMove(rawMove).uci}。`);
    render();
    const opId = state.operationId;
    await nextFrame();
    await maybeEngineMove(opId);
    return;
  }

  const piece = state.position.board[square];
  if (!isHumanPiece(piece)) {
    resetTransientState();
    render();
    return;
  }

  if (state.selectedSquare === square) {
    resetTransientState();
    render();
    return;
  }

  state.selectedSquare = square;
  state.legalTargets = legalTargetsFor(square);
  render();
}

function legalTargetsFor(square) {
  const targets = new Map();
  const moves = state.engine.legal_moves(square);
  for (const raw of moves) {
    const decoded = decodeMove(raw);
    targets.set(decoded.to, raw);
  }
  return targets;
}

function boardSvgMarkup() {
  const horizontalLines = range(0, 10).map((index) => {
    const y = index * 100;
    return `<line class="board-line" x1="0" y1="${y}" x2="800" y2="${y}" />`;
  });

  const edgeFiles = [0, 800].map(
    (x) => `<line class="board-line" x1="${x}" y1="0" x2="${x}" y2="900" />`,
  );

  const splitFiles = range(1, 8).flatMap((index) => {
    const x = index * 100;
    return [
      `<line class="board-line" x1="${x}" y1="0" x2="${x}" y2="400" />`,
      `<line class="board-line" x1="${x}" y1="500" x2="${x}" y2="900" />`,
    ];
  });

  return `
    <svg class="board-svg" viewBox="0 0 800 900" aria-hidden="true" focusable="false">
      <rect class="board-border-outer" x="-22" y="-22" width="844" height="944" rx="20" />
      <rect class="board-border-inner" x="0" y="0" width="800" height="900" rx="10" />
      <rect class="board-river" x="1" y="401" width="798" height="98" rx="4" />
      ${horizontalLines.join("")}
      ${edgeFiles.join("")}
      ${splitFiles.join("")}
      <line class="board-line palace" x1="300" y1="0" x2="500" y2="200" />
      <line class="board-line palace" x1="500" y1="0" x2="300" y2="200" />
      <line class="board-line palace" x1="300" y1="700" x2="500" y2="900" />
      <line class="board-line palace" x1="500" y1="700" x2="300" y2="900" />
      <path class="board-marker" d="${markerPathData()}" />
      <text class="river-text" x="140" y="458">楚河</text>
      <text class="river-text" x="506" y="458">汉界</text>
    </svg>
  `;
}

function markerPathData() {
  const markerSquares = [
    [1, 2],
    [7, 2],
    [0, 3],
    [2, 3],
    [4, 3],
    [6, 3],
    [8, 3],
    [1, 7],
    [7, 7],
    [0, 6],
    [2, 6],
    [4, 6],
    [6, 6],
    [8, 6],
  ];

  return markerSquares
    .map(([file, rank]) => {
      const x = file * 100;
      const y = (9 - rank) * 100;
      const hasLeft = file > 0;
      const hasRight = file < 8;
      return markerBracket(x, y, hasLeft, hasRight);
    })
    .join(" ");
}

function markerBracket(x, y, hasLeft, hasRight) {
  const gap = 14;
  const length = 18;
  const reach = 34;
  const parts = [];

  if (hasLeft) {
    parts.push(`M ${x - gap} ${y - reach} v ${length} h ${-length}`);
    parts.push(`M ${x - gap} ${y + reach} v ${-length} h ${-length}`);
  }
  if (hasRight) {
    parts.push(`M ${x + gap} ${y - reach} v ${length} h ${length}`);
    parts.push(`M ${x + gap} ${y + reach} v ${-length} h ${length}`);
  }

  return parts.join(" ");
}

function viewSide() {
  return state.boardFlipped ? oppositeSide(state.humanSide) : state.humanSide;
}

function orientedSquares() {
  const side = viewSide();
  const files = side === "white" ? range(0, FILES) : range(FILES - 1, -1, -1);
  const ranks = side === "white" ? range(RANKS - 1, -1, -1) : range(0, RANKS);
  const squares = [];

  for (const rank of ranks) {
    for (const file of files) {
      squares.push(rank * FILES + file);
    }
  }
  return squares;
}

function displayPercent(square) {
  const file = square % FILES;
  const rank = Math.floor(square / FILES);
  const side = viewSide();
  const displayFile = side === "white" ? file : 8 - file;
  const displayRow = side === "white" ? 9 - rank : rank;
  return {
    x: (displayFile / 8) * 100,
    y: (displayRow / 9) * 100,
  };
}

function buildTurnBanner() {
  if (state.position.gameOver) {
    return renderGameResult();
  }
  if (state.isThinking) {
    return "引擎正在计算应手…";
  }
  const checkText = state.position.inCheck ? "，当前被将军" : "";
  return state.position.sideToMove === state.humanSide
    ? `轮到你${checkText}`
    : `轮到引擎${checkText}`;
}

function renderLastMove() {
  if (state.position.lastMoveFrom === null || state.position.lastMoveTo === null) {
    return "-";
  }
  return `${squareToCoord(state.position.lastMoveFrom)}${squareToCoord(state.position.lastMoveTo)}`;
}

function renderGameResult() {
  if (!state.position) {
    return "-";
  }
  if (!state.position.gameOver || state.position.gameResult === "none") {
    return state.position.inCheck ? "对方已将军" : "对局进行中";
  }
  if (state.position.gameResult === "draw") {
    return "和棋";
  }

  const winner =
    state.position.gameResult === "win"
      ? state.position.sideToMove
      : oppositeSide(state.position.sideToMove);
  return winner === state.humanSide ? "你赢了" : "引擎赢了";
}

function findCheckedKingSquare(position) {
  if (!position?.inCheck) {
    return null;
  }
  const kingPiece = position.sideToMove === "white" ? "K" : "k";
  const square = position.board.findIndex((piece) => piece === kingPiece);
  return square >= 0 ? square : null;
}

function isHumanPiece(piece) {
  return Boolean(piece) && pieceSide(piece) === state.humanSide;
}

function pieceSide(piece) {
  return piece === piece.toUpperCase() ? "white" : "black";
}

function pieceTone(piece) {
  return pieceSide(piece) === "white" ? "red" : "black";
}

function describeSide(side) {
  if (side === "white") {
    return "红方行棋";
  }
  if (side === "black") {
    return "黑方行棋";
  }
  return "-";
}

function squareToCoord(square) {
  const file = square % FILES;
  const rank = Math.floor(square / FILES);
  return `${String.fromCharCode("a".charCodeAt(0) + file)}${rank}`;
}

function decodeMove(raw) {
  const from = (raw >> 7) & 0x7f;
  const to = raw & 0x7f;
  return { from, to, uci: `${squareToCoord(from)}${squareToCoord(to)}` };
}

function normalizeFen(value) {
  return value?.trim() || START_FEN;
}

function nextFrame() {
  return new Promise((resolve) => {
    requestAnimationFrame(() => resolve());
  });
}

function bindAction(element, action) {
  element.addEventListener("click", () => {
    Promise.resolve(action()).catch(handleError);
  });
}

function setControlsDisabled(disabled) {
  refs.sideSelect.disabled = disabled;
  refs.searchModeInput.disabled = disabled;
  refs.depthInput.disabled = disabled;
  refs.movetimeInput.disabled = disabled;
  refs.newGameBtn.disabled = disabled;
  refs.loadFenBtn.disabled = disabled;
  refs.fenInput.disabled = disabled;
  refs.undoBtn.disabled = disabled;
  refs.engineMoveBtn.disabled = disabled;
  if (!disabled) {
    updateSearchLimitControls();
  }
}

function resetTransientState() {
  state.selectedSquare = null;
  state.legalTargets = new Map();
}

function bumpOperation() {
  state.operationId += 1;
  return state.operationId;
}

function parseOptionalNumber(value) {
  const parsed = Number.parseInt(value, 10);
  return Number.isFinite(parsed) && parsed > 0 ? parsed : undefined;
}

function readSearchLimits() {
  const mode = refs.searchModeInput.value;
  const depth = mode === "time" ? undefined : parseBoundedNumber(refs.depthInput, 1, 32);
  const movetimeMs =
    mode === "depth" ? undefined : parseBoundedNumber(refs.movetimeInput, 25, 120000);
  return { depth, movetimeMs };
}

function updateSearchLimitControls() {
  const mode = refs.searchModeInput.value;
  refs.depthInput.disabled = refs.searchModeInput.disabled || mode === "time";
  refs.movetimeInput.disabled = refs.searchModeInput.disabled || mode === "depth";
}

function parseBoundedNumber(input, min, max) {
  const parsed = parseOptionalNumber(input.value);
  if (parsed === undefined) {
    const label = input.closest(".field")?.querySelector("span")?.textContent ?? "数值";
    throw new Error(`${label}必须大于 0。`);
  }
  const bounded = Math.min(max, Math.max(min, parsed));
  if (bounded !== parsed) {
    input.value = String(bounded);
  }
  return bounded;
}

function syncBoardPieceSize(board) {
  const width = board.getBoundingClientRect().width;
  if (!Number.isFinite(width) || width <= 0) {
    return;
  }

  const targetPieceSize = width / BOARD_WIDTH_PER_PIECE;
  const safePieceSize =
    (width * MAX_PIECE_GRID_FILL) /
    (8 + BOARD_GRID_INSET_PER_PIECE * MAX_PIECE_GRID_FILL);
  const pieceSize = Math.floor(
    Math.min(safePieceSize, MAX_PIECE_SIZE, Math.max(MIN_PIECE_SIZE, targetPieceSize)),
  );
  const gridInset = pieceSize * BOARD_GRID_INSET_PER_PIECE;
  const gridSpacing = (width - gridInset) / 8;
  const height = Math.round(gridInset + ((width - gridInset) * 9) / 8);
  board.style.setProperty("--piece-size", `${pieceSize}px`);
  board.style.setProperty("--board-piece-size", `${pieceSize}px`);
  board.style.setProperty("--board-piece-pad", `${Math.round(pieceSize * 0.55)}px`);
  board.style.setProperty("--board-grid-inset", `${Math.round(gridInset)}px`);
  board.style.setProperty("--piece-hit", `${Math.floor(Math.min(pieceSize + 12, gridSpacing * 0.96))}px`);
  board.style.setProperty("--piece-border-width", `${Math.max(2.5, pieceSize * 0.035).toFixed(2)}px`);
  board.style.setProperty("--piece-font-size", `${Math.round(pieceSize * 0.56)}px`);
  board.style.setProperty("--piece-groove-width", `${Math.max(1, pieceSize * 0.018).toFixed(2)}px`);
  board.style.aspectRatio = `${Math.round(width)} / ${height}`;
}

function oppositeSide(side) {
  return side === "white" ? "black" : "white";
}

function appendLog(message) {
  const timestamp = new Date().toLocaleTimeString("zh-CN", { hour12: false });
  refs.statusLog.textContent = `[${timestamp}] ${message}\n${refs.statusLog.textContent}`.trimEnd();
}

function handleError(error) {
  const message = error instanceof Error ? error.message : String(error);
  state.lastError = message;
  state.isThinking = false;
  appendLog(`错误: ${message}`);
  render();
  console.error(error);
}

function formatNumber(value) {
  return new Intl.NumberFormat("zh-CN").format(value);
}

function range(start, end, step = 1) {
  const values = [];
  if (step > 0) {
    for (let value = start; value < end; value += step) {
      values.push(value);
    }
  } else {
    for (let value = start; value > end; value += step) {
      values.push(value);
    }
  }
  return values;
}

boot();
