import { bindSoundUnlock, sound, syncSoundToggleButton, toggleSound } from "./sound.js";

const FILES = 9;
const RANKS = 10;
const MIN_PIECE_SIZE = 34;
const MAX_PIECE_SIZE = 142;
const BOARD_WIDTH_PER_PIECE = 6.8;
const BOARD_GRID_INSET_PER_PIECE = 1.1;
const MAX_PIECE_GRID_FILL = 0.92;
const START_FEN = "rnbakabnr/9/1c5c1/p1p1p1p1p/9/9/P1P1P1P1P/1C5C1/9/RNBAKABNR w - - 0 1";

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
  board: document.getElementById("viewer-board"),
  title: document.getElementById("viewer-title"),
  pill: document.getElementById("viewer-pill"),
  fileInput: document.getElementById("games-file-input"),
  urlInput: document.getElementById("games-url-input"),
  loadUrlBtn: document.getElementById("load-url-btn"),
  clearBtn: document.getElementById("clear-viewer-btn"),
  gameSelect: document.getElementById("game-select"),
  gameCount: document.getElementById("game-count"),
  firstBtn: document.getElementById("first-ply-btn"),
  prevBtn: document.getElementById("prev-ply-btn"),
  nextBtn: document.getElementById("next-ply-btn"),
  lastBtn: document.getElementById("last-ply-btn"),
  flipBtn: document.getElementById("viewer-flip-btn"),
  soundToggleBtn: document.getElementById("viewer-sound-toggle-btn"),
  gotoBtn: document.getElementById("goto-ply-btn"),
  plyInput: document.getElementById("ply-input"),
  plyCount: document.getElementById("ply-count"),
  white: document.getElementById("viewer-white"),
  black: document.getElementById("viewer-black"),
  result: document.getElementById("viewer-result"),
  currentMove: document.getElementById("viewer-current-move"),
  opening: document.getElementById("viewer-opening"),
  moveList: document.getElementById("move-list"),
  log: document.getElementById("viewer-log"),
};

const state = {
  games: [],
  selectedGameIndex: -1,
  positions: [],
  plyIndex: 0,
  boardOrientation: "white",
  sourceName: "",
};

bindSoundUnlock();

if (typeof ResizeObserver === "function") {
  new ResizeObserver(() => {
    syncBoardPieceSize(refs.board);
  }).observe(refs.board);
} else {
  window.addEventListener("resize", () => syncBoardPieceSize(refs.board));
}

refs.fileInput.addEventListener("change", () => {
  const file = refs.fileInput.files?.[0];
  if (!file) {
    return;
  }

  Promise.resolve(file.text())
    .then((text) => loadGamesText(text, file.name))
    .catch(handleError);
});

refs.loadUrlBtn.addEventListener("click", () => {
  Promise.resolve(loadGamesUrl()).catch(handleError);
});

refs.clearBtn.addEventListener("click", () => {
  clearViewer();
});

refs.gameSelect.addEventListener("change", () => {
  selectGame(Number(refs.gameSelect.value));
});

refs.firstBtn.addEventListener("click", () => {
  gotoPly(0);
});

refs.prevBtn.addEventListener("click", () => {
  gotoPly(state.plyIndex - 1);
});

refs.nextBtn.addEventListener("click", () => {
  gotoPly(state.plyIndex + 1);
});

refs.lastBtn.addEventListener("click", () => {
  gotoPly(currentGame()?.moves.length ?? 0);
});

refs.flipBtn.addEventListener("click", () => {
  state.boardOrientation = oppositeSide(state.boardOrientation);
  render();
});

refs.soundToggleBtn.addEventListener("click", () => {
  toggleSound(refs.soundToggleBtn);
});
syncSoundToggleButton(refs.soundToggleBtn);

refs.gotoBtn.addEventListener("click", () => {
  gotoPly(Number(refs.plyInput.value));
});

refs.plyInput.addEventListener("keydown", (event) => {
  if (event.key === "Enter") {
    gotoPly(Number(refs.plyInput.value));
  }
});

function clearViewer() {
  state.games = [];
  state.selectedGameIndex = -1;
  state.positions = [];
  state.plyIndex = 0;
  state.sourceName = "";
  refs.fileInput.value = "";
  refs.urlInput.value = "";
  appendLog("已清空。");
  render();
}

async function loadGamesUrl() {
  const url = refs.urlInput.value.trim();
  if (!url) {
    appendLog("请输入 games.jsonl URL。");
    return;
  }

  const response = await fetch(url);
  if (!response.ok) {
    throw new Error(`加载 URL 失败: HTTP ${response.status}`);
  }

  await loadGamesText(await response.text(), url);
}

function loadGamesText(text, sourceName) {
  const games = parseGamesJsonl(text);
  if (!games.length) {
    throw new Error("没有在文件中找到可回放的对局。");
  }

  state.games = games;
  state.sourceName = sourceName;
  populateGameSelect();
  selectGame(0);
  appendLog(`已加载 ${games.length} 盘: ${sourceName}`);
}

function parseGamesJsonl(text) {
  return text
    .split(/\r?\n/)
    .map((line) => line.trim())
    .filter(Boolean)
    .map((line, index) => {
      let parsed;
      try {
        parsed = JSON.parse(line);
      } catch (error) {
        throw new Error(`第 ${index + 1} 行不是合法 JSON: ${error.message}`);
      }
      return normalizeGameRecord(parsed, index + 1);
    });
}

function normalizeGameRecord(record, fallbackIndex) {
  if (!Array.isArray(record.moves)) {
    throw new Error(`第 ${fallbackIndex} 盘缺少 moves 数组。`);
  }

  return {
    index: record.index ?? fallbackIndex,
    pair: record.pair ?? null,
    opening: record.opening ?? "unknown",
    startFen: record.start_fen || START_FEN,
    white: record.white ?? "white",
    black: record.black ?? "black",
    engineAColor: record.engine_a_color ?? "",
    result: record.result ?? "*",
    outcomeA: record.outcome_a ?? "",
    winner: record.winner ?? "",
    reason: record.reason ?? "",
    plies: record.plies ?? record.moves.length,
    moves: record.moves.map((move) => String(move)),
    finalFen: record.final_fen ?? "",
    elapsedMs: record.elapsed_ms ?? null,
  };
}

function populateGameSelect() {
  refs.gameSelect.innerHTML = state.games
    .map((game, index) => {
      const pair = game.pair === null ? "" : `P${game.pair} · `;
      const label = `#${game.index} · ${pair}${game.white} vs ${game.black} · ${game.result} · ${game.moves.length}手`;
      return `<option value="${index}">${escapeHtml(label)}</option>`;
    })
    .join("");
}

function selectGame(index) {
  if (index < 0 || index >= state.games.length) {
    state.selectedGameIndex = -1;
    state.positions = [];
    state.plyIndex = 0;
    render();
    return;
  }

  state.selectedGameIndex = index;
  refs.gameSelect.value = String(index);
  state.positions = buildReplayPositions(state.games[index]);
  state.plyIndex = 0;
  render();
}

function buildReplayPositions(game) {
  const start = parseFen(game.startFen);
  const positions = [
    {
      board: start.board,
      sideToMove: start.sideToMove,
      move: null,
      captured: null,
      inCheck: isSideInCheck(start.board, start.sideToMove),
      fen: game.startFen,
    },
  ];

  let board = start.board.slice();
  let sideToMove = start.sideToMove;
  for (const move of game.moves) {
    const decoded = parseMove(move);
    const nextBoard = board.slice();
    const movedPiece = nextBoard[decoded.from];
    const captured = nextBoard[decoded.to];

    nextBoard[decoded.to] = movedPiece ?? null;
    nextBoard[decoded.from] = null;

    sideToMove = oppositeSide(sideToMove);
    positions.push({
      board: nextBoard,
      sideToMove,
      move: {
        ...decoded,
        uci: move,
        piece: movedPiece,
      },
      captured,
      inCheck: isSideInCheck(nextBoard, sideToMove),
      fen: boardToFen(nextBoard, sideToMove),
    });
    board = nextBoard;
  }

  return positions;
}

function gotoPly(value) {
  const game = currentGame();
  if (!game) {
    return;
  }

  const previousPly = state.plyIndex;
  const nextPly = clamp(Number.isFinite(value) ? Math.trunc(value) : 0, 0, game.moves.length);
  state.plyIndex = nextPly;
  render();
  playReplaySound(previousPly, nextPly);
}

function playReplaySound(previousPly, nextPly) {
  if (nextPly <= previousPly) {
    return;
  }

  const position = state.positions[nextPly];
  if (!position?.move) {
    return;
  }

  sound.play(position.inCheck ? "check" : position.captured ? "capture" : "move");
}

function currentGame() {
  return state.games[state.selectedGameIndex] ?? null;
}

function currentPosition() {
  return state.positions[state.plyIndex] ?? null;
}

function render() {
  renderBoard();
  renderGameListState();
  renderReplayStatus();
  renderMoveList();
}

function renderBoard() {
  syncBoardPieceSize(refs.board);

  const position = currentPosition();
  if (!position) {
    refs.board.innerHTML = `${boardSvgMarkup()}<div class="board-overlay"></div>`;
    return;
  }

  refs.board.innerHTML = `
    ${boardSvgMarkup()}
    <div class="board-overlay">
      ${orientedSquares()
        .map((square) => {
          const piece = position.board[square];
          const { x, y } = displayPercent(square);
          const isLastMove =
            position.move && (position.move.from === square || position.move.to === square);
          const isCheckKing = findCheckedKingSquare(position) === square;
          const classes = [
            "board-spot",
            piece ? "occupied" : "",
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
              disabled
            >${pieceMarkup}</button>
          `;
        })
        .join("")}
    </div>
  `;
}

function renderGameListState() {
  refs.gameCount.textContent = `${state.games.length} 盘`;
  refs.gameSelect.disabled = !state.games.length;
}

function renderReplayStatus() {
  const game = currentGame();
  const position = currentPosition();
  const hasGame = Boolean(game && position);
  const maxPly = game?.moves.length ?? 0;

  refs.title.textContent = hasGame
    ? `#${game.index} ${game.white} vs ${game.black}`
    : "等待加载 games.jsonl";
  refs.pill.textContent = hasGame ? `${state.sourceName || "已加载"} · ${game.result}` : "回放模式";
  refs.plyCount.textContent = `${state.plyIndex} / ${maxPly}`;
  refs.plyInput.max = String(maxPly);
  refs.plyInput.value = String(state.plyIndex);

  refs.white.textContent = game?.white ?? "-";
  refs.black.textContent = game?.black ?? "-";
  refs.result.textContent = game
    ? `${game.result}${game.reason ? ` · ${game.reason}` : ""}${game.winner ? ` · ${game.winner}` : ""}`
    : "-";
  refs.currentMove.textContent = renderCurrentMoveText(position, state.plyIndex);
  refs.opening.textContent = game ? game.opening : "-";

  refs.firstBtn.disabled = !hasGame || state.plyIndex === 0;
  refs.prevBtn.disabled = !hasGame || state.plyIndex === 0;
  refs.nextBtn.disabled = !hasGame || state.plyIndex >= maxPly;
  refs.lastBtn.disabled = !hasGame || state.plyIndex >= maxPly;
  refs.gotoBtn.disabled = !hasGame;
  refs.plyInput.disabled = !hasGame;
}

function renderCurrentMoveText(position, plyIndex) {
  if (!position) {
    return "-";
  }
  if (!position.move) {
    return "开局局面";
  }

  const side = plyIndex % 2 === 1 ? "红方" : "黑方";
  const captured = position.captured ? `，吃 ${PIECE_NAMES[position.captured]}` : "";
  return `${plyIndex}. ${side} ${position.move.uci}${captured}`;
}

function renderMoveList() {
  const game = currentGame();
  if (!game) {
    refs.moveList.innerHTML = `<p class="empty-state">载入 games.jsonl 后显示走法。</p>`;
    return;
  }

  const rows = [];
  for (let index = 0; index < game.moves.length; index += 2) {
    const redPly = index + 1;
    const blackPly = index + 2;
    rows.push(`
      <div class="move-row">
        <span class="move-number">${Math.floor(index / 2) + 1}</span>
        ${moveButton(redPly, game.moves[index])}
        ${game.moves[index + 1] ? moveButton(blackPly, game.moves[index + 1]) : '<span></span>'}
      </div>
    `);
  }

  refs.moveList.innerHTML = rows.join("");
  refs.moveList.querySelectorAll("[data-ply]").forEach((button) => {
    button.addEventListener("click", () => {
      gotoPly(Number(button.dataset.ply));
    });
  });
  scrollActiveMoveWithinList();
}

function moveButton(ply, move) {
  const active = ply === state.plyIndex ? "active-move" : "";
  return `<button type="button" class="move-button ${active}" data-ply="${ply}">${escapeHtml(move)}</button>`;
}

function scrollActiveMoveWithinList() {
  const activeMove = refs.moveList.querySelector(".active-move");
  if (!activeMove) {
    return;
  }

  const listTop = refs.moveList.scrollTop;
  const listBottom = listTop + refs.moveList.clientHeight;
  const moveTop = activeMove.offsetTop;
  const moveBottom = moveTop + activeMove.offsetHeight;

  if (moveTop < listTop) {
    refs.moveList.scrollTop = moveTop;
  } else if (moveBottom > listBottom) {
    refs.moveList.scrollTop = moveBottom - refs.moveList.clientHeight;
  }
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

function parseFen(fen) {
  const [placement, activeColor = "w"] = fen.trim().split(/\s+/);
  const rows = placement.split("/");
  if (rows.length !== RANKS) {
    throw new Error(`FEN 行数应为 10，实际为 ${rows.length}: ${fen}`);
  }

  const board = Array(FILES * RANKS).fill(null);
  rows.forEach((row, rowIndex) => {
    let file = 0;
    for (const char of row) {
      if (/\d/.test(char)) {
        file += Number(char);
        continue;
      }
      if (!PIECE_GLYPHS[char]) {
        throw new Error(`FEN 中包含未知棋子: ${char}`);
      }
      if (file >= FILES) {
        throw new Error(`FEN 行过长: ${row}`);
      }
      const rank = 9 - rowIndex;
      board[rank * FILES + file] = char;
      file += 1;
    }
    if (file !== FILES) {
      throw new Error(`FEN 行宽应为 9，实际为 ${file}: ${row}`);
    }
  });

  return {
    board,
    sideToMove: activeColor === "b" ? "black" : "white",
  };
}

function boardToFen(board, sideToMove) {
  const rows = [];
  for (let rank = 9; rank >= 0; rank -= 1) {
    let row = "";
    let empty = 0;
    for (let file = 0; file < FILES; file += 1) {
      const piece = board[rank * FILES + file];
      if (!piece) {
        empty += 1;
        continue;
      }
      if (empty) {
        row += String(empty);
        empty = 0;
      }
      row += piece;
    }
    if (empty) {
      row += String(empty);
    }
    rows.push(row);
  }
  return `${rows.join("/")} ${sideToMove === "black" ? "b" : "w"} - - 0 1`;
}

function isSideInCheck(board, side) {
  const kingPiece = side === "white" ? "K" : "k";
  const kingSquare = board.findIndex((piece) => piece === kingPiece);
  if (kingSquare < 0) {
    return false;
  }

  const attackerSide = oppositeSide(side);
  return board.some((piece, square) => {
    return piece && pieceSide(piece) === attackerSide && attacksSquare(board, square, piece, kingSquare);
  });
}

function findCheckedKingSquare(position) {
  if (!position?.inCheck) {
    return null;
  }
  const kingPiece = position.sideToMove === "white" ? "K" : "k";
  const square = position.board.findIndex((piece) => piece === kingPiece);
  return square >= 0 ? square : null;
}

function attacksSquare(board, from, piece, target) {
  const fromFile = from % FILES;
  const fromRank = Math.floor(from / FILES);
  const targetFile = target % FILES;
  const targetRank = Math.floor(target / FILES);
  const deltaFile = targetFile - fromFile;
  const deltaRank = targetRank - fromRank;
  const absFile = Math.abs(deltaFile);
  const absRank = Math.abs(deltaRank);
  const side = pieceSide(piece);

  switch (piece.toLowerCase()) {
    case "k":
      return (
        (fromFile === targetFile && countBetween(board, from, target) === 0) ||
        (absFile + absRank === 1 && isPalaceSquare(targetFile, targetRank, side))
      );
    case "a":
      return absFile === 1 && absRank === 1 && isPalaceSquare(targetFile, targetRank, side);
    case "b": {
      if (absFile !== 2 || absRank !== 2 || !isBishopHomeRank(targetRank, side)) {
        return false;
      }
      const eye = squareAt(fromFile + deltaFile / 2, fromRank + deltaRank / 2);
      return board[eye] === null;
    }
    case "n": {
      if (!((absFile === 1 && absRank === 2) || (absFile === 2 && absRank === 1))) {
        return false;
      }
      const legFile = fromFile + (absFile === 2 ? Math.sign(deltaFile) : 0);
      const legRank = fromRank + (absRank === 2 ? Math.sign(deltaRank) : 0);
      return board[squareAt(legFile, legRank)] === null;
    }
    case "r":
      return isStraightLine(from, target) && countBetween(board, from, target) === 0;
    case "c":
      return isStraightLine(from, target) && countBetween(board, from, target) === 1;
    case "p":
      return attacksWithPawn(side, fromFile, fromRank, targetFile, targetRank);
    default:
      return false;
  }
}

function attacksWithPawn(side, fromFile, fromRank, targetFile, targetRank) {
  if (side === "white") {
    return (
      (targetFile === fromFile && targetRank === fromRank + 1) ||
      (fromRank >= 5 && targetRank === fromRank && Math.abs(targetFile - fromFile) === 1)
    );
  }

  return (
    (targetFile === fromFile && targetRank === fromRank - 1) ||
    (fromRank <= 4 && targetRank === fromRank && Math.abs(targetFile - fromFile) === 1)
  );
}

function isStraightLine(from, target) {
  return from % FILES === target % FILES || Math.floor(from / FILES) === Math.floor(target / FILES);
}

function countBetween(board, from, target) {
  if (!isStraightLine(from, target)) {
    return -1;
  }

  const fromFile = from % FILES;
  const fromRank = Math.floor(from / FILES);
  const targetFile = target % FILES;
  const targetRank = Math.floor(target / FILES);
  const fileStep = Math.sign(targetFile - fromFile);
  const rankStep = Math.sign(targetRank - fromRank);
  let file = fromFile + fileStep;
  let rank = fromRank + rankStep;
  let pieces = 0;

  while (file !== targetFile || rank !== targetRank) {
    if (board[squareAt(file, rank)]) {
      pieces += 1;
    }
    file += fileStep;
    rank += rankStep;
  }

  return pieces;
}

function isPalaceSquare(file, rank, side) {
  if (file < 3 || file > 5) {
    return false;
  }
  return side === "white" ? rank >= 0 && rank <= 2 : rank >= 7 && rank <= 9;
}

function isBishopHomeRank(rank, side) {
  return side === "white" ? rank <= 4 : rank >= 5;
}

function squareAt(file, rank) {
  return rank * FILES + file;
}

function parseMove(move) {
  const match = /^([a-i])([0-9])([a-i])([0-9])$/.exec(move);
  if (!match) {
    throw new Error(`不支持的走法格式: ${move}`);
  }
  return {
    from: coordToSquare(match[1], match[2]),
    to: coordToSquare(match[3], match[4]),
  };
}

function coordToSquare(fileChar, rankChar) {
  const file = fileChar.charCodeAt(0) - "a".charCodeAt(0);
  const rank = Number(rankChar);
  return rank * FILES + file;
}

function squareToCoord(square) {
  const file = square % FILES;
  const rank = Math.floor(square / FILES);
  return `${String.fromCharCode("a".charCodeAt(0) + file)}${rank}`;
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

function orientedSquares() {
  const files = state.boardOrientation === "white" ? range(0, FILES) : range(FILES - 1, -1, -1);
  const ranks = state.boardOrientation === "white" ? range(RANKS - 1, -1, -1) : range(0, RANKS);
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
  const displayFile = state.boardOrientation === "white" ? file : 8 - file;
  const displayRow = state.boardOrientation === "white" ? 9 - rank : rank;
  return {
    x: (displayFile / 8) * 100,
    y: (displayRow / 9) * 100,
  };
}

function pieceTone(piece) {
  return pieceSide(piece) === "white" ? "red" : "black";
}

function pieceSide(piece) {
  return piece === piece.toUpperCase() ? "white" : "black";
}

function oppositeSide(side) {
  return side === "white" ? "black" : "white";
}

function appendLog(message) {
  const timestamp = new Date().toLocaleTimeString("zh-CN", { hour12: false });
  refs.log.textContent = `[${timestamp}] ${message}\n${refs.log.textContent}`.trimEnd();
}

function handleError(error) {
  const message = error instanceof Error ? error.message : String(error);
  appendLog(`错误: ${message}`);
  console.error(error);
  render();
}

function escapeHtml(value) {
  return String(value)
    .replaceAll("&", "&amp;")
    .replaceAll("<", "&lt;")
    .replaceAll(">", "&gt;")
    .replaceAll('"', "&quot;");
}

function clamp(value, min, max) {
  return Math.min(max, Math.max(min, value));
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

render();
