use serde::{Deserialize, Serialize};
use smallvec::SmallVec;

use crate::attacks;
use crate::nnue::NnueAccumulatorState;

pub const FILES: i8 = 9;
pub const RANKS: i8 = 10;
pub const BOARD_LEN: usize = 90;
type PieceBitboard = u128;
pub(crate) type MoveList = SmallVec<[Move; 128]>;
pub const STARTPOS_FEN: &str =
    "rnbakabnr/9/1c5c1/p1p1p1p1p/9/9/P1P1P1P1P/1C5C1/9/RNBAKABNR w - - 0 1";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Color {
    White,
    Black,
}

impl Color {
    pub const ALL: [Self; 2] = [Self::White, Self::Black];

    pub const fn opposite(self) -> Self {
        match self {
            Self::White => Self::Black,
            Self::Black => Self::White,
        }
    }

    pub const fn forward(self) -> i8 {
        match self {
            Self::White => 1,
            Self::Black => -1,
        }
    }

    pub const fn index(self) -> usize {
        match self {
            Self::White => 0,
            Self::Black => 1,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum PieceKind {
    Rook,
    Advisor,
    Cannon,
    Pawn,
    Knight,
    Bishop,
    King,
}

impl PieceKind {
    pub const ALL: [Self; 7] = [
        Self::Rook,
        Self::Advisor,
        Self::Cannon,
        Self::Pawn,
        Self::Knight,
        Self::Bishop,
        Self::King,
    ];

    pub const fn index(self) -> usize {
        match self {
            Self::Rook => 0,
            Self::Advisor => 1,
            Self::Cannon => 2,
            Self::Pawn => 3,
            Self::Knight => 4,
            Self::Bishop => 5,
            Self::King => 6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Piece {
    pub color: Color,
    pub kind: PieceKind,
}

impl Piece {
    pub const fn new(color: Color, kind: PieceKind) -> Self {
        Self { color, kind }
    }

    pub fn from_fen(ch: char) -> Option<Self> {
        let color = if ch.is_ascii_uppercase() {
            Color::White
        } else {
            Color::Black
        };
        let kind = match ch.to_ascii_lowercase() {
            'r' => PieceKind::Rook,
            'a' => PieceKind::Advisor,
            'c' => PieceKind::Cannon,
            'p' => PieceKind::Pawn,
            'n' => PieceKind::Knight,
            'b' => PieceKind::Bishop,
            'k' => PieceKind::King,
            _ => return None,
        };
        Some(Self { color, kind })
    }

    pub const fn fen(self) -> char {
        let ch = match self.kind {
            PieceKind::Rook => 'r',
            PieceKind::Advisor => 'a',
            PieceKind::Cannon => 'c',
            PieceKind::Pawn => 'p',
            PieceKind::Knight => 'n',
            PieceKind::Bishop => 'b',
            PieceKind::King => 'k',
        };
        match self.color {
            Color::White => ch.to_ascii_uppercase(),
            Color::Black => ch,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Square(pub u8);

impl Square {
    pub const fn from_index(index: u8) -> Self {
        Self(index)
    }

    pub fn from_coords(file: i8, rank: i8) -> Option<Self> {
        if !(0..FILES).contains(&file) || !(0..RANKS).contains(&rank) {
            return None;
        }
        Some(Self((rank * FILES + file) as u8))
    }

    pub fn from_coord_text(text: &str) -> Result<Self, MoveError> {
        if text.len() != 2 {
            return Err(MoveError::InvalidSquare(text.to_string()));
        }
        let bytes = text.as_bytes();
        let file = bytes[0] as char;
        let rank = bytes[1] as char;
        if !('a'..='i').contains(&file) || !('0'..='9').contains(&rank) {
            return Err(MoveError::InvalidSquare(text.to_string()));
        }
        Self::from_coords((bytes[0] - b'a') as i8, (bytes[1] - b'0') as i8)
            .ok_or_else(|| MoveError::InvalidSquare(text.to_string()))
    }

    pub const fn index(self) -> usize {
        self.0 as usize
    }

    pub const fn file(self) -> i8 {
        (self.0 % FILES as u8) as i8
    }

    pub const fn rank(self) -> i8 {
        (self.0 / FILES as u8) as i8
    }

    pub fn offset(self, df: i8, dr: i8) -> Option<Self> {
        Self::from_coords(self.file() + df, self.rank() + dr)
    }

    pub fn flip(self) -> Self {
        Self::from_coords(self.file(), 9 - self.rank()).expect("valid square")
    }

    pub fn in_palace(self, color: Color) -> bool {
        let file = self.file();
        let rank = self.rank();
        (3..=5).contains(&file)
            && match color {
                Color::White => (0..=2).contains(&rank),
                Color::Black => (7..=9).contains(&rank),
            }
    }

    pub fn on_own_side(self, color: Color) -> bool {
        match color {
            Color::White => self.rank() <= 4,
            Color::Black => self.rank() >= 5,
        }
    }

    pub fn crossed_river(self, color: Color) -> bool {
        !self.on_own_side(color)
    }

    pub fn coord(self) -> String {
        let mut out = String::with_capacity(2);
        out.push((b'a' + self.file() as u8) as char);
        out.push((b'0' + self.rank() as u8) as char);
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Move(u16);

impl Move {
    pub const NONE: Self = Self(u16::MAX);

    pub const fn new(from: Square, to: Square) -> Self {
        Self(((from.0 as u16) << 7) | to.0 as u16)
    }

    pub const fn from_raw(raw: u16) -> Self {
        Self(raw)
    }

    pub const fn from(self) -> Square {
        Square(((self.0 >> 7) & 0x7f) as u8)
    }

    pub const fn to(self) -> Square {
        Square((self.0 & 0x7f) as u8)
    }

    pub const fn is_none(self) -> bool {
        self.0 == u16::MAX
    }

    pub const fn raw(self) -> u16 {
        self.0
    }

    pub fn uci(self) -> String {
        if self.is_none() {
            return "0000".to_string();
        }
        format!("{}{}", self.from().coord(), self.to().coord())
    }
}

impl Default for Move {
    fn default() -> Self {
        Self::NONE
    }
}

#[derive(Debug, thiserror::Error)]
pub enum MoveError {
    #[error("invalid FEN: {0}")]
    InvalidFen(String),
    #[error("invalid square: {0}")]
    InvalidSquare(String),
    #[error("invalid move: {0}")]
    InvalidMove(String),
    #[error("illegal move: {0}")]
    IllegalMove(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum RepetitionResult {
    None,
    Draw,
    Win,
    Lose,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EvalDetails {
    pub side_to_move: Color,
    pub white_perspective: i32,
    pub final_score: i32,
    pub error: Option<String>,
}

#[derive(Debug, Clone)]
pub struct SearchPosition {
    pub board: [Option<Piece>; BOARD_LEN],
    pub side_to_move: Color,
    pub in_check: bool,
    pub game_over: bool,
    pub game_result: RepetitionResult,
    pub last_move_from: Option<Square>,
    pub last_move_to: Option<Square>,
}

#[derive(Debug, Clone)]
pub(crate) struct Undo {
    pub(crate) mv: Move,
    pub(crate) moved: Piece,
    pub(crate) captured: Option<Piece>,
    prev_halfmove_clock: u16,
    prev_fullmove_number: u16,
    prev_key: u64,
    prev_pawn_key: u64,
    prev_occupied: attacks::Bitboard,
    prev_plies_from_null: u16,
    gave_check: bool,
}

#[derive(Debug, Clone, Copy)]
struct NullUndo {
    prev_halfmove_clock: u16,
    prev_fullmove_number: u16,
    prev_key: u64,
    prev_plies_from_null: u16,
}

#[derive(Debug, Clone, Copy)]
struct HistoryEntry {
    key: u64,
}

#[derive(Debug, Clone)]
pub struct Position {
    board: [Option<Piece>; BOARD_LEN],
    side_to_move: Color,
    halfmove_clock: u16,
    fullmove_number: u16,
    key: u64,
    pawn_key: u64,
    occupied: attacks::Bitboard,
    occupied_by_color: [PieceBitboard; 2],
    piece_bb: [[PieceBitboard; 7]; 2],
    plies_from_null: u16,
    king_sq: [Square; 2],
    piece_counts: [[u8; 7]; 2],
    undo_stack: Vec<Undo>,
    null_move_stack: Vec<NullUndo>,
    history: Vec<HistoryEntry>,
    nnue_states: Vec<NnueAccumulatorState>,
    nnue_ply: usize,
}

impl Default for Position {
    fn default() -> Self {
        Self::from_fen(STARTPOS_FEN).expect("valid start position")
    }
}

impl Position {
    pub fn from_fen(fen: &str) -> Result<Self, MoveError> {
        let mut board = [None; BOARD_LEN];
        let mut piece_counts = [[0_u8; 7]; 2];
        let mut occupied_by_color = [0_u128; 2];
        let mut piece_bb = [[0_u128; 7]; 2];
        let mut king_sq = [Square::from_index(0), Square::from_index(0)];
        let mut pawn_key = 0_u64;
        let tokens: Vec<_> = fen.split_whitespace().collect();
        if tokens.len() < 2 {
            return Err(MoveError::InvalidFen(fen.to_string()));
        }

        let rows: Vec<_> = tokens[0].split('/').collect();
        if rows.len() != RANKS as usize {
            return Err(MoveError::InvalidFen(fen.to_string()));
        }

        for (row_index, row) in rows.iter().enumerate() {
            let rank = 9 - row_index as i8;
            let mut file = 0_i8;
            for ch in row.chars() {
                if ch.is_ascii_digit() {
                    file += ch.to_digit(10).unwrap_or(0) as i8;
                    continue;
                }
                let sq = Square::from_coords(file, rank)
                    .ok_or_else(|| MoveError::InvalidFen(fen.to_string()))?;
                let piece =
                    Piece::from_fen(ch).ok_or_else(|| MoveError::InvalidFen(fen.to_string()))?;
                board[sq.index()] = Some(piece);
                piece_counts[piece.color.index()][piece.kind.index()] += 1;
                let bit = square_bb(sq);
                occupied_by_color[piece.color.index()] |= bit;
                piece_bb[piece.color.index()][piece.kind.index()] |= bit;
                if piece.kind == PieceKind::Pawn {
                    pawn_key ^= zobrist_piece(sq, piece);
                }
                if piece.kind == PieceKind::King {
                    king_sq[piece.color.index()] = sq;
                }
                file += 1;
            }
            if file != FILES {
                return Err(MoveError::InvalidFen(fen.to_string()));
            }
        }

        for color in Color::ALL {
            if piece_counts[color.index()][PieceKind::King.index()] != 1 {
                return Err(MoveError::InvalidFen(format!(
                    "position must contain exactly one {:?} king",
                    color
                )));
            }
        }

        let side_to_move = match tokens[1] {
            "w" | "W" => Color::White,
            "b" | "B" => Color::Black,
            _ => return Err(MoveError::InvalidFen(fen.to_string())),
        };

        let halfmove_clock = match tokens.get(4) {
            Some(value) => value
                .parse::<u16>()
                .map_err(|_| MoveError::InvalidFen(fen.to_string()))?,
            None => 0,
        };
        let fullmove_number = match tokens.get(5) {
            Some(value) => {
                let parsed = value
                    .parse::<u16>()
                    .map_err(|_| MoveError::InvalidFen(fen.to_string()))?;
                if parsed == 0 {
                    return Err(MoveError::InvalidFen(fen.to_string()));
                }
                parsed
            }
            None => 1,
        };

        let mut position = Self {
            board,
            side_to_move,
            halfmove_clock,
            fullmove_number,
            key: 0,
            pawn_key,
            occupied: attacks::occupied_from_board(&board),
            occupied_by_color,
            piece_bb,
            plies_from_null: 0,
            king_sq,
            piece_counts,
            undo_stack: Vec::new(),
            null_move_stack: Vec::new(),
            history: Vec::new(),
            nnue_states: vec![NnueAccumulatorState::default()],
            nnue_ply: 0,
        };
        position.key = position.compute_key();
        position.history.push(HistoryEntry { key: position.key });
        Ok(position)
    }

    pub fn to_fen(&self) -> String {
        let mut out = String::new();
        for rank in (0..RANKS).rev() {
            let mut empty = 0;
            for file in 0..FILES {
                let sq = Square::from_coords(file, rank).expect("square");
                match self.board[sq.index()] {
                    Some(piece) => {
                        if empty > 0 {
                            out.push(char::from(b'0' + empty as u8));
                            empty = 0;
                        }
                        out.push(piece.fen());
                    }
                    None => empty += 1,
                }
            }
            if empty > 0 {
                out.push(char::from(b'0' + empty as u8));
            }
            if rank != 0 {
                out.push('/');
            }
        }

        out.push(' ');
        out.push(match self.side_to_move {
            Color::White => 'w',
            Color::Black => 'b',
        });
        out.push_str(" - - ");
        out.push_str(&self.halfmove_clock.to_string());
        out.push(' ');
        out.push_str(&self.fullmove_number.to_string());
        out
    }

    pub fn board(&self) -> &[Option<Piece>; BOARD_LEN] {
        &self.board
    }

    pub fn side_to_move(&self) -> Color {
        self.side_to_move
    }

    pub fn halfmove_clock(&self) -> u16 {
        self.halfmove_clock
    }

    pub fn fullmove_number(&self) -> u16 {
        self.fullmove_number
    }

    pub fn key(&self) -> u64 {
        self.key
    }

    pub fn piece_counts(&self) -> &[[u8; 7]; 2] {
        &self.piece_counts
    }

    pub fn king_square(&self, color: Color) -> Square {
        self.king_sq[color.index()]
    }

    pub fn piece_at(&self, sq: Square) -> Option<Piece> {
        self.board[sq.index()]
    }

    pub(crate) fn pawn_hash(&self) -> u64 {
        self.pawn_key
    }

    pub(crate) fn occupied_count(&self) -> usize {
        self.occupied.as_u128().count_ones() as usize
    }

    pub(crate) fn nnue_state(&self) -> &NnueAccumulatorState {
        &self.nnue_states[self.nnue_ply]
    }

    pub(crate) fn nnue_parts_mut(
        &mut self,
    ) -> (
        &[Option<Piece>; BOARD_LEN],
        u128,
        [Square; 2],
        usize,
        &mut [NnueAccumulatorState],
        &[Undo],
    ) {
        (
            &self.board,
            self.occupied.as_u128(),
            self.king_sq,
            self.nnue_ply,
            &mut self.nnue_states,
            &self.undo_stack,
        )
    }

    pub fn last_move(&self) -> Option<Move> {
        self.undo_stack.last().map(|undo| undo.mv)
    }

    pub(crate) fn previous_move_contexts(
        &self,
    ) -> (Option<Piece>, Option<Square>, Option<Piece>, Option<Square>) {
        let prev = self
            .undo_stack
            .last()
            .map(|undo| (Some(undo.moved), Some(undo.mv.to())))
            .unwrap_or((None, None));
        let prev2 = self
            .undo_stack
            .iter()
            .rev()
            .nth(1)
            .map(|undo| (Some(undo.moved), Some(undo.mv.to())))
            .unwrap_or((None, None));
        (prev.0, prev.1, prev2.0, prev2.1)
    }

    pub fn parse_uci_move(&self, text: &str) -> Result<Move, MoveError> {
        let text = text.trim().to_ascii_lowercase();
        if text.len() < 4 {
            return Err(MoveError::InvalidMove(text));
        }
        let from = Square::from_coord_text(&text[..2])?;
        let to = Square::from_coord_text(&text[2..4])?;
        let mv = Move::new(from, to);
        if self
            .legal_moves()
            .into_iter()
            .any(|candidate| candidate == mv)
        {
            return Ok(mv);
        }
        Err(MoveError::IllegalMove(text))
    }

    pub fn apply_uci_moves<I, S>(&mut self, moves: I) -> Result<(), MoveError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        for text in moves {
            let mv = self.parse_uci_move(text.as_ref())?;
            self.do_move(mv)?;
        }
        Ok(())
    }

    pub fn legal_moves(&self) -> Vec<Move> {
        self.generate_legal_moves_mut(false).into_vec()
    }

    pub fn legal_captures(&self) -> Vec<Move> {
        self.generate_legal_moves_mut(true).into_vec()
    }

    pub fn has_legal_moves(&self) -> bool {
        self.has_legal_moves_with_check(self.side_in_check())
    }

    pub(crate) fn has_legal_moves_with_check(&self, in_check: bool) -> bool {
        let occupied = self.occupied();
        let occupied_u128 = occupied.as_u128();
        let side = self.side_to_move;
        let enemy = side.opposite();
        let own_bb = self.occupied_by_color[side.index()];
        let enemy_bb = self.occupied_by_color[enemy.index()];
        let target_mask = !own_bb;
        let (king_danger_from, king_cannon_lines) = self.king_legality_masks(in_check);
        // Check L1-table non-king pieces first so 99% of nodes confirm
        // non-stalemate without touching the large rook/cannon magic tables.
        const CHECK_ORDER: [PieceKind; 7] = [
            PieceKind::Pawn,
            PieceKind::Advisor,
            PieceKind::Bishop,
            PieceKind::Knight,
            PieceKind::King,
            PieceKind::Rook,
            PieceKind::Cannon,
        ];
        for kind in CHECK_ORDER {
            let mut pieces = self.piece_bitboard(side, kind);
            while pieces != 0 {
                let index = pieces.trailing_zeros() as usize;
                pieces &= pieces - 1;
                let from = Square::from_index(index as u8);
                let piece = Piece::new(side, kind);
                let mut targets = match kind {
                    PieceKind::Pawn => attacks::pawn_attacks(side, from).as_u128() & target_mask,
                    PieceKind::Advisor => attacks::advisor_attacks(from).as_u128() & target_mask,
                    PieceKind::King => {
                        let mut mask = attacks::king_attacks(from).as_u128() & target_mask;
                        let enemy_king = self.king_sq[enemy.index()];
                        if enemy_king.file() == from.file() && self.clear_line(from, enemy_king) {
                            mask |= square_bb(enemy_king);
                        }
                        mask
                    }
                    PieceKind::Bishop => {
                        attacks::bishop_attacks(from, occupied).as_u128() & target_mask
                    }
                    PieceKind::Knight => {
                        attacks::knight_attacks(from, occupied).as_u128() & target_mask
                    }
                    PieceKind::Rook => {
                        attacks::rook_attacks(from, occupied).as_u128() & target_mask
                    }
                    PieceKind::Cannon => {
                        (attacks::rook_attacks(from, occupied).as_u128() & !occupied_u128)
                            | (attacks::cannon_attacks(from, occupied).as_u128() & enemy_bb)
                    }
                };
                if !in_check
                    && kind != PieceKind::King
                    && (square_bb(from) & king_danger_from) == 0
                    && (targets & !king_cannon_lines) != 0
                {
                    return true;
                }
                while targets != 0 {
                    let to = Square::from_index(targets.trailing_zeros() as u8);
                    targets &= targets - 1;
                    if self.is_pseudo_legal_move_legal(Move::new(from, to), piece) {
                        return true;
                    }
                }
            }
        }
        false
    }

    pub fn do_move(&mut self, mv: Move) -> Result<(), MoveError> {
        if !self.is_legal(mv) {
            return Err(MoveError::IllegalMove(mv.uci()));
        }
        self.do_move_internal(mv, None)
    }

    pub(crate) fn do_move_unchecked(&mut self, mv: Move) -> Result<(), MoveError> {
        self.do_move_internal(mv, None)
    }

    pub(crate) fn do_move_with_check_hint(
        &mut self,
        mv: Move,
        gave_check: bool,
    ) -> Result<(), MoveError> {
        self.do_move_internal(mv, Some(gave_check))
    }

    fn do_move_internal(
        &mut self,
        mv: Move,
        gave_check_hint: Option<bool>,
    ) -> Result<(), MoveError> {
        let from = mv.from();
        let to = mv.to();
        let moved = self.board[from.index()]
            .ok_or_else(|| MoveError::InvalidMove(format!("no piece on {}", from.coord())))?;
        if moved.color != self.side_to_move {
            return Err(MoveError::IllegalMove(mv.uci()));
        }
        if let Some(target) = self.board[to.index()] {
            if target.color == moved.color {
                return Err(MoveError::IllegalMove(mv.uci()));
            }
        }
        let gave_check = gave_check_hint.unwrap_or_else(|| self.gives_check(mv));

        let captured = self.board[to.index()];
        let undo = Undo {
            mv,
            moved,
            captured,
            prev_halfmove_clock: self.halfmove_clock,
            prev_fullmove_number: self.fullmove_number,
            prev_key: self.key,
            prev_pawn_key: self.pawn_key,
            prev_occupied: self.occupied,
            prev_plies_from_null: self.plies_from_null,
            gave_check: false,
        };

        self.board[from.index()] = None;
        self.board[to.index()] = Some(moved);
        let from_bb = attacks::Bitboard::from_square(from);
        let to_bb = attacks::Bitboard::from_square(to);
        let from_piece_bb = square_bb(from);
        let to_piece_bb = square_bb(to);
        self.occupied = (self.occupied & !from_bb) | to_bb;
        self.occupied_by_color[moved.color.index()] &= !from_piece_bb;
        self.occupied_by_color[moved.color.index()] |= to_piece_bb;
        self.piece_bb[moved.color.index()][moved.kind.index()] &= !from_piece_bb;
        self.piece_bb[moved.color.index()][moved.kind.index()] |= to_piece_bb;
        if let Some(piece) = captured {
            self.piece_counts[piece.color.index()][piece.kind.index()] -= 1;
            self.occupied_by_color[piece.color.index()] &= !to_piece_bb;
            self.piece_bb[piece.color.index()][piece.kind.index()] &= !to_piece_bb;
        }
        if moved.kind == PieceKind::King {
            self.king_sq[moved.color.index()] = to;
        }

        self.halfmove_clock = if moved.kind == PieceKind::Pawn || captured.is_some() {
            0
        } else {
            self.halfmove_clock.saturating_add(1)
        };
        self.plies_from_null = self.plies_from_null.saturating_add(1);
        if moved.color == Color::Black {
            self.fullmove_number = self.fullmove_number.saturating_add(1);
        }

        self.key ^= zobrist_piece(from, moved);
        if let Some(piece) = captured {
            self.key ^= zobrist_piece(to, piece);
            if piece.kind == PieceKind::Pawn {
                self.pawn_key ^= zobrist_piece(to, piece);
            }
        }
        self.key ^= zobrist_piece(to, moved);
        if moved.kind == PieceKind::Pawn {
            self.pawn_key ^= zobrist_piece(from, moved);
            self.pawn_key ^= zobrist_piece(to, moved);
        }
        self.key ^= zobrist_side();

        self.side_to_move = self.side_to_move.opposite();
        let next_ply = self.nnue_ply + 1;
        if next_ply < self.nnue_states.len() {
            self.nnue_states[next_ply].computed = [false; 2];
        } else {
            self.nnue_states.push(NnueAccumulatorState::default());
        }
        self.nnue_ply = next_ply;
        self.undo_stack.push(Undo { gave_check, ..undo });
        self.history.push(HistoryEntry { key: self.key });
        Ok(())
    }

    pub fn undo_move(&mut self) -> Option<Move> {
        let undo = self.undo_stack.pop()?;
        self.history.pop();
        self.side_to_move = undo.moved.color;
        self.board[undo.mv.from().index()] = Some(undo.moved);
        self.board[undo.mv.to().index()] = undo.captured;
        let from_piece_bb = square_bb(undo.mv.from());
        let to_piece_bb = square_bb(undo.mv.to());
        self.occupied_by_color[undo.moved.color.index()] &= !to_piece_bb;
        self.occupied_by_color[undo.moved.color.index()] |= from_piece_bb;
        self.piece_bb[undo.moved.color.index()][undo.moved.kind.index()] &= !to_piece_bb;
        self.piece_bb[undo.moved.color.index()][undo.moved.kind.index()] |= from_piece_bb;
        if let Some(captured) = undo.captured {
            self.piece_counts[captured.color.index()][captured.kind.index()] += 1;
            self.occupied_by_color[captured.color.index()] |= to_piece_bb;
            self.piece_bb[captured.color.index()][captured.kind.index()] |= to_piece_bb;
        }
        if undo.moved.kind == PieceKind::King {
            self.king_sq[undo.moved.color.index()] = undo.mv.from();
        }
        self.halfmove_clock = undo.prev_halfmove_clock;
        self.fullmove_number = undo.prev_fullmove_number;
        self.key = undo.prev_key;
        self.pawn_key = undo.prev_pawn_key;
        self.occupied = undo.prev_occupied;
        self.plies_from_null = undo.prev_plies_from_null;
        debug_assert!(self.nnue_ply > 0);
        self.nnue_ply -= 1;
        Some(undo.mv)
    }

    pub(crate) fn do_null_move(&mut self) {
        self.null_move_stack.push(NullUndo {
            prev_halfmove_clock: self.halfmove_clock,
            prev_fullmove_number: self.fullmove_number,
            prev_key: self.key,
            prev_plies_from_null: self.plies_from_null,
        });
        if self.side_to_move == Color::Black {
            self.fullmove_number = self.fullmove_number.saturating_add(1);
        }
        self.side_to_move = self.side_to_move.opposite();
        self.halfmove_clock = self.halfmove_clock.saturating_add(1);
        self.plies_from_null = 0;
        self.key ^= zobrist_side();
    }

    pub(crate) fn undo_null_move(&mut self) -> bool {
        let Some(undo) = self.null_move_stack.pop() else {
            return false;
        };
        self.side_to_move = self.side_to_move.opposite();
        self.halfmove_clock = undo.prev_halfmove_clock;
        self.fullmove_number = undo.prev_fullmove_number;
        self.key = undo.prev_key;
        self.plies_from_null = undo.prev_plies_from_null;
        true
    }

    pub fn is_in_check(&self, color: Color) -> bool {
        self.is_square_attacked(self.king_sq[color.index()], color.opposite())
    }

    #[inline(always)]
    pub(crate) fn side_in_check(&self) -> bool {
        let in_check = if self.plies_from_null > 0 {
            if let Some(last) = self.undo_stack.last() {
                last.gave_check
            } else {
                self.is_in_check(self.side_to_move)
            }
        } else if !self.null_move_stack.is_empty() {
            false
        } else {
            self.is_in_check(self.side_to_move)
        };
        debug_assert_eq!(in_check, self.is_in_check(self.side_to_move));
        in_check
    }

    pub fn is_draw(&self) -> bool {
        self.halfmove_clock >= 120
    }

    pub fn is_repetition(&self) -> bool {
        self.first_repetition_cycle().is_some()
    }

    pub fn repetition_result(&self) -> RepetitionResult {
        let Some(cycle_len) = self.first_repetition_cycle() else {
            return RepetitionResult::None;
        };
        self.classify_repetition_interval(cycle_len)
    }

    pub fn repetition_outcome(&self, search_ply: usize) -> Option<RepetitionResult> {
        let cycle_len = self.repetition_interval(search_ply)?;
        Some(self.classify_repetition_interval(cycle_len))
    }

    fn classify_repetition_interval(&self, cycle_len: usize) -> RepetitionResult {
        let mut our_checks = 0;
        let mut their_checks = 0;
        let mut our_moves = 0;
        let mut their_moves = 0;
        let len = self.undo_stack.len();
        for i in 0..cycle_len {
            let gave_check = self.undo_stack[len - 1 - i].gave_check;
            if i % 2 == 0 {
                their_moves += 1;
                if gave_check {
                    their_checks += 1;
                }
            } else {
                our_moves += 1;
                if gave_check {
                    our_checks += 1;
                }
            }
        }

        let we_check_every_move = our_moves > 0 && our_checks == our_moves;
        let they_check_every_move = their_moves > 0 && their_checks == their_moves;
        match (we_check_every_move, they_check_every_move) {
            (true, false) => RepetitionResult::Lose,
            (false, true) => RepetitionResult::Win,
            _ => self.classify_perpetual_chase(cycle_len),
        }
    }

    pub fn game_result(&self) -> RepetitionResult {
        if let Some(repetition) = self.repetition_outcome(0) {
            return repetition;
        }
        if self.is_draw() {
            return RepetitionResult::Draw;
        }
        if !self.has_legal_moves() {
            return RepetitionResult::Lose;
        }
        RepetitionResult::None
    }

    pub fn snapshot(&self) -> SearchPosition {
        let result = self.game_result();
        let last_move = self.last_move();
        SearchPosition {
            board: self.board,
            side_to_move: self.side_to_move,
            in_check: self.is_in_check(self.side_to_move),
            game_over: result != RepetitionResult::None,
            game_result: result,
            last_move_from: last_move.map(Move::from),
            last_move_to: last_move.map(Move::to),
        }
    }

    pub fn perft(&self, depth: u8) -> u64 {
        if depth == 0 {
            return 1;
        }
        let moves = self.legal_moves();
        if depth == 1 {
            return moves.len() as u64;
        }
        let mut clone = self.clone();
        let mut nodes = 0_u64;
        for mv in moves {
            clone.do_move(mv).expect("legal move");
            nodes += clone.perft(depth - 1);
            clone.undo_move();
        }
        nodes
    }

    #[cfg(test)]
    pub(crate) fn see(&self, mv: Move) -> i32 {
        if !self.is_legal(mv) {
            return 0;
        }
        self.see_legal_capture(mv)
    }

    pub(crate) fn see_legal_capture(&self, mv: Move) -> i32 {
        let from = mv.from();
        let to = mv.to();
        let Some(moved) = self.piece_at(from) else {
            return 0;
        };
        let Some(captured) = self.piece_at(to) else {
            return 0;
        };
        if moved.color == captured.color {
            return 0;
        }

        let mut gain = [0_i32; 32];
        let mut depth = 0_usize;
        gain[0] = see_piece_value(captured.kind);

        let target = to;
        let mut occupied = self.occupied.as_u128();
        let mut side = moved.color;
        let mut moved_kind = moved.kind;
        let mut attacker_square = from;

        loop {
            depth += 1;
            gain[depth] = see_piece_value(moved_kind) - gain[depth - 1];
            if (-gain[depth - 1]).max(gain[depth]) < 0 {
                break;
            }

            let attacker_bb = square_bb(attacker_square);
            occupied &= !attacker_bb;
            // A cannon can lose its attack when its only screen moves away.
            // Rebuild the set so both disappearing and revealed attacks count.
            let attackers =
                self.attackers_to_bitboard(target, attacks::Bitboard::from_u128(occupied));

            side = side.opposite();
            let side_attackers = attackers & self.occupied_by_color[side.index()] & occupied;
            let Some((next_kind, next_square)) =
                self.least_valuable_legal_attacker(side_attackers, side, target, occupied)
            else {
                break;
            };
            moved_kind = next_kind;
            attacker_square = next_square;
            if depth + 1 >= gain.len() {
                break;
            }
        }

        for index in (1..depth).rev() {
            gain[index - 1] = -(-gain[index - 1]).max(gain[index]);
        }
        gain[0]
    }

    #[cfg(test)]
    pub(crate) fn see_sign(&self, mv: Move, threshold: i32) -> bool {
        if let (Some(moved), Some(captured)) = (self.piece_at(mv.from()), self.piece_at(mv.to())) {
            if moved.color != captured.color
                && see_piece_value(captured.kind) - see_piece_value(moved.kind) >= threshold
                && self.is_legal(mv)
            {
                return true;
            }
        }
        self.see(mv) >= threshold
    }

    #[cfg(test)]
    pub(crate) fn see_sign_legal_capture(&self, mv: Move, threshold: i32) -> bool {
        if let (Some(moved), Some(captured)) = (self.piece_at(mv.from()), self.piece_at(mv.to())) {
            if moved.color != captured.color
                && see_piece_value(captured.kind) - see_piece_value(moved.kind) >= threshold
            {
                return true;
            }
        }
        self.see_legal_capture(mv) >= threshold
    }

    pub(crate) fn gives_check(&self, mv: Move) -> bool {
        let Some(moved) = self.piece_at(mv.from()) else {
            return false;
        };
        let side = moved.color;
        let enemy = side.opposite();
        let target = self.king_sq[enemy.index()];
        if side == self.side_to_move
            && (self.piece_bitboard(side, PieceKind::Bishop) & HALF_BOARD_MASK[enemy.index()]) == 0
            && (self.piece_bitboard(side, PieceKind::Advisor) & PALACE_MASK[enemy.index()]) == 0
        {
            let from_bit = square_bb(mv.from());
            let to_bit = square_bb(mv.to());
            let ek_lines = attacks::rook_pseudo_attacks(target).as_u128();
            let direct_possible = match moved.kind {
                PieceKind::Rook | PieceKind::Cannon | PieceKind::King => (to_bit & ek_lines) != 0,
                PieceKind::Knight => {
                    (to_bit & attacks::knight_pseudo_attacks(target).as_u128()) != 0
                }
                PieceKind::Pawn => (to_bit & attacks::pawn_attacks_to(side, target).as_u128()) != 0,
                PieceKind::Advisor | PieceKind::Bishop => false,
            };
            if !direct_possible {
                let own_cannons = self.piece_bitboard(side, PieceKind::Cannon);
                let own_sliders = self.piece_bitboard(side, PieceKind::Rook)
                    | own_cannons
                    | square_bb(self.king_sq[side.index()]);
                let slider_discovered = (from_bit & ek_lines) != 0 && (own_sliders & ek_lines) != 0;
                let cannon_screen = (to_bit & ek_lines) != 0
                    && self.board[mv.to().index()].is_none()
                    && (own_cannons & ek_lines) != 0;
                let knight_discovered = (from_bit & attacks::knight_to_leg_mask(target).as_u128())
                    != 0
                    && (self.piece_bitboard(side, PieceKind::Knight)
                        & attacks::knight_pseudo_attacks(target).as_u128())
                        != 0;
                if !slider_discovered && !cannon_screen && !knight_discovered {
                    debug_assert!(
                        !self.is_square_attacked_after_move_by_bitboards(target, side, mv, moved)
                    );
                    return false;
                }
            }
        }
        self.is_square_attacked_after_move_by_bitboards(target, side, mv, moved)
    }

    #[cfg(test)]
    pub(crate) fn least_attacker_value(&self, target: Square, by: Color) -> i32 {
        self.least_attacker_value_from_bitboards(
            target,
            by,
            self.occupied,
            |kind| self.piece_bitboard(by, kind),
            self.piece_at(target),
        )
    }

    #[cfg(test)]
    pub(crate) fn least_attacker_value_after_move(
        &self,
        target: Square,
        by: Color,
        mv: Move,
    ) -> i32 {
        let Some(moved) = self.piece_at(mv.from()) else {
            return 0;
        };
        let from_bb = attacks::Bitboard::from_square(mv.from());
        let to_bb = attacks::Bitboard::from_square(mv.to());
        let occupied = (self.occupied & !from_bb) | to_bb;
        let captured = self.piece_at(mv.to());
        let from_piece_bb = square_bb(mv.from());
        let to_piece_bb = square_bb(mv.to());

        self.least_attacker_value_from_bitboards(
            target,
            by,
            occupied,
            |kind| {
                self.piece_bitboard_after_move(
                    by,
                    kind,
                    moved,
                    captured,
                    from_piece_bb,
                    to_piece_bb,
                )
            },
            self.piece_at_after_move(target, mv, moved),
        )
    }

    /// Returns true iff `by` attacks `target` with a non-king piece whose SEE
    /// value is strictly less than `max_value` (and `by`'s king does not attack
    /// `target`, matching `least_attacker_value` semantics where King has SEE 0).
    pub(crate) fn has_attacker_below(&self, target: Square, by: Color, max_value: i32) -> bool {
        let target_is_enemy_king =
            self.piece_at(target) == Some(Piece::new(by.opposite(), PieceKind::King));
        self.has_attacker_below_occupied(target, by, self.occupied, max_value, target_is_enemy_king)
    }

    /// Same as `has_attacker_below` after a quiet move `mv` by `by.opposite()`,
    /// where `by`'s piece bitboards are unchanged and only occupancy updates.
    pub(crate) fn has_attacker_below_after_quiet(
        &self,
        target: Square,
        by: Color,
        mv: Move,
        max_value: i32,
    ) -> bool {
        let from_bb = attacks::Bitboard::from_square(mv.from());
        let to_bb = attacks::Bitboard::from_square(mv.to());
        let occupied = (self.occupied & !from_bb) | to_bb;
        self.has_attacker_below_occupied(target, by, occupied, max_value, false)
    }

    #[inline(always)]
    fn has_attacker_below_occupied(
        &self,
        target: Square,
        by: Color,
        occupied: attacks::Bitboard,
        max_value: i32,
        target_is_enemy_king: bool,
    ) -> bool {
        if max_value <= see_piece_value(PieceKind::Pawn) {
            return false;
        }
        let kings = self.piece_bitboard(by, PieceKind::King);
        if (attacks::king_attacks(target).as_u128() & kings) != 0 {
            return false;
        }
        let rook_lines = attacks::rook_pseudo_attacks(target).as_u128();
        if target_is_enemy_king
            && (rook_lines & kings) != 0
            && (attacks::rook_attacks(target, occupied).as_u128() & kings) != 0
        {
            return false;
        }

        let pawns = self.piece_bitboard(by, PieceKind::Pawn);
        if pawns != 0 && (attacks::pawn_attacks_to(by, target).as_u128() & pawns) != 0 {
            return true;
        }
        if max_value <= see_piece_value(PieceKind::Advisor) {
            return false;
        }
        let advisors = self.piece_bitboard(by, PieceKind::Advisor);
        if advisors != 0 && (attacks::advisor_attacks(target).as_u128() & advisors) != 0 {
            return true;
        }
        let bishops = self.piece_bitboard(by, PieceKind::Bishop);
        if (bishops & attacks::bishop_pseudo_attacks(target).as_u128()) != 0
            && (attacks::bishop_attacks(target, occupied).as_u128() & bishops) != 0
        {
            return true;
        }
        if max_value <= see_piece_value(PieceKind::Knight) {
            return false;
        }
        let knights = self.piece_bitboard(by, PieceKind::Knight);
        if (knights & attacks::knight_pseudo_attacks(target).as_u128()) != 0
            && (attacks::knight_to_attacks(target, occupied).as_u128() & knights) != 0
        {
            return true;
        }
        if max_value <= see_piece_value(PieceKind::Cannon) {
            return false;
        }
        let cannons = self.piece_bitboard(by, PieceKind::Cannon);
        if (cannons & rook_lines) != 0
            && (attacks::cannon_attacks(target, occupied).as_u128() & cannons) != 0
        {
            return true;
        }
        if max_value <= see_piece_value(PieceKind::Rook) {
            return false;
        }
        let rooks = self.piece_bitboard(by, PieceKind::Rook);
        (rooks & rook_lines) != 0
            && (attacks::rook_attacks(target, occupied).as_u128() & rooks) != 0
    }

    #[cfg(test)]
    fn piece_bitboard_after_move(
        &self,
        color: Color,
        kind: PieceKind,
        moved: Piece,
        captured: Option<Piece>,
        from_piece_bb: PieceBitboard,
        to_piece_bb: PieceBitboard,
    ) -> PieceBitboard {
        let mut bitboard = self.piece_bitboard(color, kind);
        if captured.is_some_and(|piece| piece.color == color && piece.kind == kind) {
            bitboard &= !to_piece_bb;
        }
        if moved.color == color && moved.kind == kind {
            bitboard &= !from_piece_bb;
            bitboard |= to_piece_bb;
        }
        bitboard
    }

    #[cfg(test)]
    fn least_attacker_value_from_bitboards<F>(
        &self,
        target: Square,
        by: Color,
        occupied: attacks::Bitboard,
        mut pieces: F,
        target_occupant: Option<Piece>,
    ) -> i32
    where
        F: FnMut(PieceKind) -> PieceBitboard,
    {
        let rook_lines = attacks::rook_pseudo_attacks(target).as_u128();
        let kings = pieces(PieceKind::King);
        let adjacent_king = attacks::king_attacks(target).as_u128() & kings;
        let flying_king = if target_occupant == Some(Piece::new(by.opposite(), PieceKind::King))
            && (rook_lines & kings) != 0
        {
            attacks::rook_attacks(target, occupied).as_u128() & kings
        } else {
            0
        };
        if adjacent_king | flying_king != 0 {
            return 0;
        }

        let pawns = pieces(PieceKind::Pawn);
        if pawns != 0 && attacks::pawn_attacks_to(by, target).as_u128() & pawns != 0 {
            return see_piece_value(PieceKind::Pawn);
        }
        let advisors = pieces(PieceKind::Advisor);
        if advisors != 0 && attacks::advisor_attacks(target).as_u128() & advisors != 0 {
            return see_piece_value(PieceKind::Advisor);
        }
        let bishops = pieces(PieceKind::Bishop);
        if bishops & attacks::bishop_pseudo_attacks(target).as_u128() != 0
            && attacks::bishop_attacks(target, occupied).as_u128() & bishops != 0
        {
            return see_piece_value(PieceKind::Bishop);
        }
        let knights = pieces(PieceKind::Knight);
        if knights & attacks::knight_pseudo_attacks(target).as_u128() != 0
            && attacks::knight_to_attacks(target, occupied).as_u128() & knights != 0
        {
            return see_piece_value(PieceKind::Knight);
        }
        let cannons = pieces(PieceKind::Cannon);
        if cannons & rook_lines != 0
            && attacks::cannon_attacks(target, occupied).as_u128() & cannons != 0
        {
            return see_piece_value(PieceKind::Cannon);
        }

        let rooks = pieces(PieceKind::Rook);
        if target_occupant == Some(Piece::new(by, PieceKind::Rook))
            || (rooks & rook_lines != 0
                && attacks::rook_attacks(target, occupied).as_u128() & rooks != 0)
        {
            return see_piece_value(PieceKind::Rook);
        }

        0
    }

    pub fn board_string(&self) -> String {
        let mut out = String::new();
        out.push_str("\n+---+---+---+---+---+---+---+---+---+\n");
        for rank in (0..RANKS).rev() {
            for file in 0..FILES {
                let sq = Square::from_coords(file, rank).expect("square");
                let cell = self.board[sq.index()]
                    .map(|piece| piece.fen().to_string())
                    .unwrap_or_else(|| " ".to_string());
                out.push_str(&format!("| {:1} ", cell));
            }
            out.push_str(&format!(
                "| {}\n+---+---+---+---+---+---+---+---+---+\n",
                rank
            ));
        }
        out.push_str("  a   b   c   d   e   f   g   h   i\n");
        out
    }

    fn compute_key(&self) -> u64 {
        let mut key = 0_u64;
        for index in 0..BOARD_LEN {
            if let Some(piece) = self.board[index] {
                key ^= zobrist_piece(Square::from_index(index as u8), piece);
            }
        }
        if self.side_to_move == Color::Black {
            key ^= zobrist_side();
        }
        key
    }

    fn first_repetition_cycle(&self) -> Option<usize> {
        let max_lookback = self.repetition_lookback_limit();
        if max_lookback < 4 {
            return None;
        }
        let current = self.history.last()?.key;
        for diff in (4..=max_lookback).step_by(2) {
            if self.history[self.history.len() - 1 - diff].key == current {
                return Some(diff);
            }
        }
        None
    }

    fn repetition_interval(&self, search_ply: usize) -> Option<usize> {
        let max_lookback = self.repetition_lookback_limit();
        if max_lookback < 4 {
            return None;
        }

        let current = self.history.last()?.key;
        let mut matches = 0;
        for diff in (4..=max_lookback).step_by(2) {
            if self.history[self.history.len() - 1 - diff].key != current {
                continue;
            }
            matches += 1;
            if matches == 2 || search_ply > diff {
                return Some(diff);
            }
        }
        None
    }

    fn repetition_lookback_limit(&self) -> usize {
        let stack_max = self.history.len().saturating_sub(1);
        usize::min(self.plies_from_null as usize, stack_max)
    }

    fn classify_perpetual_chase(&self, cycle_len: usize) -> RepetitionResult {
        let mut rollback = self.clone();
        let mut piece_ids = rollback.init_chase_piece_ids();

        let us = rollback.side_to_move;
        let them = us.opposite();
        let mut chase = [u16::MAX; 2];

        for _ in 0..cycle_len {
            let Some(mv) = rollback.last_move() else {
                return RepetitionResult::Draw;
            };
            if rollback
                .undo_stack
                .last()
                .map(|undo| undo.gave_check)
                .unwrap_or(false)
            {
                return RepetitionResult::Draw;
            }

            if chase[rollback.side_to_move.opposite().index()] == 0 {
                if chase[rollback.side_to_move.index()] == 0 {
                    break;
                }
                undo_chase_piece_id_move(&mut piece_ids, mv);
                rollback.undo_move();
                continue;
            }

            let after = rollback.chased_by(rollback.side_to_move.opposite(), &piece_ids);
            undo_chase_piece_id_move(&mut piece_ids, mv);
            rollback.undo_move();
            let before = rollback.chased_by(rollback.side_to_move, &piece_ids);
            chase[rollback.side_to_move.index()] &= after & !before;
        }

        let we_chase = chase[us.index()] != 0;
        let they_chase = chase[them.index()] != 0;
        match (we_chase, they_chase) {
            (true, false) => RepetitionResult::Lose,
            (false, true) => RepetitionResult::Win,
            _ => RepetitionResult::Draw,
        }
    }

    fn init_chase_piece_ids(&self) -> [i8; BOARD_LEN] {
        let mut ids = [-1_i8; BOARD_LEN];
        let mut next = [0_i8; 2];
        for index in 0..BOARD_LEN {
            if let Some(piece) = self.board[index] {
                ids[index] = next[piece.color.index()];
                next[piece.color.index()] += 1;
            }
        }
        ids
    }

    fn chased_by(&self, attacker: Color, piece_ids: &[i8; BOARD_LEN]) -> u16 {
        let mut chase = 0_u16;
        let enemy = attacker.opposite();

        for from_index in 0..BOARD_LEN {
            let from = Square::from_index(from_index as u8);
            let Some(piece) = self.board[from_index] else {
                continue;
            };
            if piece.color != attacker || matches!(piece.kind, PieceKind::King | PieceKind::Pawn) {
                continue;
            }

            for to_index in 0..BOARD_LEN {
                let to = Square::from_index(to_index as u8);
                let Some(victim) = self.board[to_index] else {
                    continue;
                };
                if victim.color != enemy || !is_chase_victim(attacker, victim, to) {
                    continue;
                }
                if !self.piece_attacks_square(piece, from, to) {
                    continue;
                }

                let victim_id = piece_ids[to_index];
                if !(0..=15).contains(&victim_id) {
                    continue;
                }

                let mv = Move::new(from, to);
                if !self.legal_move_for_color(attacker, mv) {
                    continue;
                }

                if matches!(piece.kind, PieceKind::Knight | PieceKind::Cannon)
                    && victim.kind == PieceKind::Rook
                {
                    chase |= 1_u16 << victim_id;
                    continue;
                }

                if matches!(piece.kind, PieceKind::Advisor | PieceKind::Bishop)
                    && matches!(
                        victim.kind,
                        PieceKind::Rook | PieceKind::Cannon | PieceKind::Knight
                    )
                {
                    chase |= 1_u16 << victim_id;
                    continue;
                }

                if !self.true_chase(attacker, mv) {
                    continue;
                }

                if piece.kind == victim.kind {
                    if self.can_reverse_chase(enemy, Move::new(to, from)) {
                        continue;
                    }
                }

                chase |= 1_u16 << victim_id;
            }
        }

        chase
    }

    fn legal_move_for_color(&self, color: Color, mv: Move) -> bool {
        let from = mv.from();
        let to = mv.to();
        let Some(piece) = self.piece_at(from) else {
            return false;
        };
        let Some(target) = self.piece_at(to) else {
            return false;
        };
        if piece.color != color || target.color == color {
            return false;
        }
        if !self.piece_attacks_square(piece, from, to) {
            return false;
        }

        let mut trial = self.clone();
        trial.side_to_move = color;
        if trial.do_move(mv).is_err() {
            return false;
        }
        !trial.is_in_check(color)
    }

    fn true_chase(&self, attacker: Color, mv: Move) -> bool {
        if !self.legal_move_for_color(attacker, mv) {
            return false;
        }

        let mut trial = self.clone();
        trial.side_to_move = attacker;
        if trial.do_move(mv).is_err() {
            return false;
        }

        let target = mv.to();
        let defender = trial.side_to_move;
        for from_index in 0..BOARD_LEN {
            let from = Square::from_index(from_index as u8);
            let Some(piece) = trial.board[from_index] else {
                continue;
            };
            if piece.color != defender || !trial.piece_attacks_square(piece, from, target) {
                continue;
            }
            if trial.legal_move_for_color(defender, Move::new(from, target)) {
                return false;
            }
        }
        true
    }

    fn can_reverse_chase(&self, attacker: Color, mv: Move) -> bool {
        self.legal_move_for_color(attacker, mv)
    }

    fn generate_pseudo_moves(&self, captures_only: bool, out: &mut MoveList) {
        let side = self.side_to_move;
        let target_mask = if captures_only {
            self.occupied_by_color[side.opposite().index()]
        } else {
            !self.occupied_by_color[side.index()]
        };
        self.generate_pseudo_moves_masked(target_mask, out);
    }

    fn generate_pseudo_moves_masked(&self, target_mask: PieceBitboard, out: &mut MoveList) {
        out.clear();
        let occupied = self.occupied();
        let occupied_u128 = occupied.as_u128();
        let side = self.side_to_move;
        let enemy_bb = self.occupied_by_color[side.opposite().index()];
        let quiet_mask = target_mask & !occupied_u128;
        let capture_mask = target_mask & enemy_bb;
        let mut pieces = self.occupied_by_color[side.index()];
        while pieces != 0 {
            let index = pieces.trailing_zeros() as usize;
            pieces &= pieces - 1;
            let from = Square::from_index(index as u8);
            let piece = self.board[index].expect("occupied piece");
            let mut targets = match piece.kind {
                PieceKind::Rook => attacks::rook_attacks(from, occupied).as_u128() & target_mask,
                PieceKind::Cannon => {
                    let mut mask = 0_u128;
                    if quiet_mask != 0 {
                        mask |= attacks::rook_attacks(from, occupied).as_u128() & quiet_mask;
                    }
                    if capture_mask != 0 {
                        mask |= attacks::cannon_attacks(from, occupied).as_u128() & capture_mask;
                    }
                    mask
                }
                PieceKind::Knight => {
                    attacks::knight_attacks(from, occupied).as_u128() & target_mask
                }
                PieceKind::Bishop => {
                    attacks::bishop_attacks(from, occupied).as_u128() & target_mask
                }
                PieceKind::Advisor => attacks::advisor_attacks(from).as_u128() & target_mask,
                PieceKind::Pawn => attacks::pawn_attacks(side, from).as_u128() & target_mask,
                PieceKind::King => {
                    let mut mask = attacks::king_attacks(from).as_u128() & target_mask;
                    let enemy_king = self.king_sq[side.opposite().index()];
                    let ek_bit = square_bb(enemy_king);
                    if (target_mask & ek_bit) != 0
                        && enemy_king.file() == from.file()
                        && self.clear_line(from, enemy_king)
                    {
                        mask |= ek_bit;
                    }
                    mask
                }
            };
            while targets != 0 {
                let to = Square::from_index(targets.trailing_zeros() as u8);
                targets &= targets - 1;
                out.push(Move::new(from, to));
            }
        }
    }

    #[inline(always)]
    fn king_legality_masks(&self, in_check: bool) -> (PieceBitboard, PieceBitboard) {
        if in_check {
            return (!0_u128, !0_u128);
        }
        let side = self.side_to_move;
        let enemy = side.opposite();
        if (self.piece_bitboard(enemy, PieceKind::Bishop) & HALF_BOARD_MASK[side.index()]) != 0 {
            return (!0_u128, !0_u128);
        }
        let own_king = self.king_sq[side.index()];
        let king_lines = attacks::rook_pseudo_attacks(own_king).as_u128();
        let enemy_cannons = self.piece_bitboard(enemy, PieceKind::Cannon);
        let enemy_sliders = self.piece_bitboard(enemy, PieceKind::Rook)
            | enemy_cannons
            | square_bb(self.king_sq[enemy.index()]);
        let mut danger_from = if (enemy_sliders & king_lines) != 0 {
            king_lines
        } else {
            0
        };
        if (self.piece_bitboard(enemy, PieceKind::Knight)
            & attacks::knight_pseudo_attacks(own_king).as_u128())
            != 0
        {
            danger_from |= attacks::knight_to_leg_mask(own_king).as_u128();
        }
        let cannon_lines = if (enemy_cannons & king_lines) != 0 {
            king_lines
        } else {
            0
        };
        (danger_from, cannon_lines)
    }

    pub(crate) fn generate_legal_moves_mut(&self, captures_only: bool) -> MoveList {
        self.generate_legal_moves_with_check(captures_only, self.side_in_check())
    }

    pub(crate) fn generate_legal_moves_with_check(
        &self,
        captures_only: bool,
        in_check: bool,
    ) -> MoveList {
        let mut pseudo = MoveList::new();
        self.generate_pseudo_moves(captures_only, &mut pseudo);
        let (king_danger_from, king_cannon_lines) = self.king_legality_masks(in_check);
        let mut legal = MoveList::new();
        for mv in pseudo {
            let moved = self.board[mv.from().index()].expect("pseudo move piece");
            let safe_fast = !in_check
                && moved.kind != PieceKind::King
                && (square_bb(mv.from()) & king_danger_from) == 0
                && (captures_only || (square_bb(mv.to()) & king_cannon_lines) == 0);
            if safe_fast || self.is_pseudo_legal_move_legal(mv, moved) {
                legal.push(mv);
            }
        }
        legal
    }

    #[cfg(test)]
    pub(crate) fn generate_legal_quiet_checks_mut(&self) -> MoveList {
        self.generate_legal_quiet_checks_with_check(self.side_in_check())
    }

    pub(crate) fn generate_legal_quiet_checks_with_check(&self, in_check: bool) -> MoveList {
        let occupied = self.occupied();
        let empty_mask = !occupied.as_u128();
        let side = self.side_to_move;
        let enemy_king = self.king_sq[side.opposite().index()];
        let ek_lines = attacks::rook_pseudo_attacks(enemy_king).as_u128();
        let ek_knight_legs = attacks::knight_to_leg_mask(enemy_king).as_u128();
        let ek_knights = attacks::knight_pseudo_attacks(enemy_king).as_u128();
        let discovered_from = ek_lines | ek_knight_legs;
        let has_line_cannon = (self.piece_bitboard(side, PieceKind::Cannon) & ek_lines) != 0;
        let direct_pawn_targets = attacks::pawn_attacks_to(side, enemy_king).as_u128();
        let (king_danger_from, king_cannon_lines) = self.king_legality_masks(in_check);

        let mut checks = MoveList::new();
        let mut pieces = self.occupied_by_color[side.index()];
        while pieces != 0 {
            let index = pieces.trailing_zeros() as usize;
            pieces &= pieces - 1;
            let from = Square::from_index(index as u8);
            let from_bit = square_bb(from);
            let piece = self.board[index].expect("occupied piece");
            let may_discover = (from_bit & discovered_from) != 0;

            let target_filter = if may_discover {
                empty_mask
            } else {
                match piece.kind {
                    PieceKind::Rook | PieceKind::Cannon => empty_mask & ek_lines,
                    PieceKind::Knight => {
                        empty_mask & (ek_knights | if has_line_cannon { ek_lines } else { 0 })
                    }
                    PieceKind::Pawn => {
                        empty_mask
                            & (direct_pawn_targets | if has_line_cannon { ek_lines } else { 0 })
                    }
                    PieceKind::Advisor | PieceKind::Bishop | PieceKind::King => {
                        if has_line_cannon {
                            empty_mask & ek_lines
                        } else {
                            continue;
                        }
                    }
                }
            };
            if target_filter == 0 {
                continue;
            }

            let mut targets = match piece.kind {
                PieceKind::Rook | PieceKind::Cannon => {
                    attacks::rook_attacks(from, occupied).as_u128() & target_filter
                }
                PieceKind::Knight => {
                    attacks::knight_attacks(from, occupied).as_u128() & target_filter
                }
                PieceKind::Bishop => {
                    attacks::bishop_attacks(from, occupied).as_u128() & target_filter
                }
                PieceKind::Advisor => attacks::advisor_attacks(from).as_u128() & target_filter,
                PieceKind::Pawn => attacks::pawn_attacks(side, from).as_u128() & target_filter,
                PieceKind::King => attacks::king_attacks(from).as_u128() & target_filter,
            };

            let from_safe =
                !in_check && piece.kind != PieceKind::King && (from_bit & king_danger_from) == 0;
            while targets != 0 {
                let to = Square::from_index(targets.trailing_zeros() as u8);
                targets &= targets - 1;
                let mv = Move::new(from, to);
                if self.is_square_attacked_after_move_by_bitboards(enemy_king, side, mv, piece) {
                    let safe_fast = from_safe && (square_bb(to) & king_cannon_lines) == 0;
                    if safe_fast || self.is_pseudo_legal_move_legal(mv, piece) {
                        checks.push(mv);
                    }
                }
            }
        }
        checks
    }

    pub(crate) fn generate_legal_quiets_with_check(&self, in_check: bool) -> MoveList {
        let mut pseudo = MoveList::new();
        self.generate_pseudo_moves_masked(!self.occupied.as_u128(), &mut pseudo);
        let (king_danger_from, king_cannon_lines) = self.king_legality_masks(in_check);
        let mut quiets = MoveList::new();
        for mv in pseudo {
            let moved = self.board[mv.from().index()].expect("pseudo quiet piece");
            let safe_fast = !in_check
                && moved.kind != PieceKind::King
                && (square_bb(mv.from()) & king_danger_from) == 0
                && (square_bb(mv.to()) & king_cannon_lines) == 0;
            if safe_fast || self.is_pseudo_legal_move_legal(mv, moved) {
                quiets.push(mv);
            }
        }
        quiets
    }

    #[inline(always)]
    fn is_pseudo_legal_move_legal(&self, mv: Move, moved: Piece) -> bool {
        let king_square = if moved.kind == PieceKind::King {
            mv.to()
        } else {
            self.king_sq[moved.color.index()]
        };
        !self.is_square_attacked_after_move_by_bitboards(
            king_square,
            moved.color.opposite(),
            mv,
            moved,
        )
    }

    pub(crate) fn is_legal(&self, mv: Move) -> bool {
        self.is_legal_with_check(mv, self.side_in_check())
    }

    pub(crate) fn is_legal_with_check(&self, mv: Move, in_check: bool) -> bool {
        if mv.is_none() {
            return false;
        }

        let from = mv.from();
        let to = mv.to();
        let Some(moved) = self.piece_at(from) else {
            return false;
        };
        if moved.color != self.side_to_move {
            return false;
        }
        let target = self.piece_at(to);
        if target.is_some_and(|piece| piece.color == self.side_to_move) {
            return false;
        }
        if !self.piece_can_move_to_square(moved, from, to) {
            return false;
        }
        if !in_check && moved.kind != PieceKind::King {
            let (king_danger_from, king_cannon_lines) = self.king_legality_masks(false);
            if (square_bb(from) & king_danger_from) == 0
                && (target.is_some() || (square_bb(to) & king_cannon_lines) == 0)
            {
                return true;
            }
        }

        self.is_pseudo_legal_move_legal(mv, moved)
    }

    fn occupied(&self) -> attacks::Bitboard {
        self.occupied
    }

    fn piece_bitboard(&self, color: Color, kind: PieceKind) -> PieceBitboard {
        self.piece_bb[color.index()][kind.index()]
    }

    fn is_square_attacked(&self, target: Square, by: Color) -> bool {
        if self.board[target.index()] == Some(Piece::new(by, PieceKind::Rook)) {
            return true;
        }

        let occupied = self.occupied();
        let pawns = self.piece_bitboard(by, PieceKind::Pawn);
        if pawns != 0 && (attacks::pawn_attacks_to(by, target).as_u128() & pawns) != 0 {
            return true;
        }
        let rook_lines = attacks::rook_pseudo_attacks(target).as_u128();
        let rooks = self.piece_bitboard(by, PieceKind::Rook);
        let kings = self.piece_bitboard(by, PieceKind::King);
        let king_ray_mask =
            if self.board[target.index()] == Some(Piece::new(by.opposite(), PieceKind::King)) {
                rooks | kings
            } else {
                rooks
            };
        if (king_ray_mask & rook_lines) != 0
            && (attacks::rook_attacks(target, occupied).as_u128() & king_ray_mask) != 0
        {
            return true;
        }
        let cannons = self.piece_bitboard(by, PieceKind::Cannon);
        if (cannons & rook_lines) != 0
            && (attacks::cannon_attacks(target, occupied).as_u128() & cannons) != 0
        {
            return true;
        }
        let knights = self.piece_bitboard(by, PieceKind::Knight);
        if (knights & attacks::knight_pseudo_attacks(target).as_u128()) != 0
            && (attacks::knight_to_attacks(target, occupied).as_u128() & knights) != 0
        {
            return true;
        }
        if kings != 0 && (attacks::king_attacks(target).as_u128() & kings) != 0 {
            return true;
        }
        let bishops = self.piece_bitboard(by, PieceKind::Bishop);
        if (bishops & attacks::bishop_pseudo_attacks(target).as_u128()) != 0
            && (attacks::bishop_attacks(target, occupied).as_u128() & bishops) != 0
        {
            return true;
        }
        let advisors = self.piece_bitboard(by, PieceKind::Advisor);
        advisors != 0 && (attacks::advisor_attacks(target).as_u128() & advisors) != 0
    }

    fn attackers_to_bitboard(&self, target: Square, occupied: attacks::Bitboard) -> PieceBitboard {
        let occupied_mask = occupied.as_u128();
        let rook_lines = attacks::rook_pseudo_attacks(target).as_u128();
        let knights = (self.piece_bitboard(Color::White, PieceKind::Knight)
            | self.piece_bitboard(Color::Black, PieceKind::Knight))
            & occupied_mask;
        let rooks = (self.piece_bitboard(Color::White, PieceKind::Rook)
            | self.piece_bitboard(Color::Black, PieceKind::Rook))
            & occupied_mask;
        let cannons = (self.piece_bitboard(Color::White, PieceKind::Cannon)
            | self.piece_bitboard(Color::Black, PieceKind::Cannon))
            & occupied_mask;
        let bishops = (self.piece_bitboard(Color::White, PieceKind::Bishop)
            | self.piece_bitboard(Color::Black, PieceKind::Bishop))
            & occupied_mask;
        let advisors = (self.piece_bitboard(Color::White, PieceKind::Advisor)
            | self.piece_bitboard(Color::Black, PieceKind::Advisor))
            & occupied_mask;
        let kings = (self.piece_bitboard(Color::White, PieceKind::King)
            | self.piece_bitboard(Color::Black, PieceKind::King))
            & occupied_mask;

        let mut attackers = 0_u128;
        for color in Color::ALL {
            let pawns = self.piece_bitboard(color, PieceKind::Pawn) & occupied_mask;
            if pawns != 0 {
                attackers |= attacks::pawn_attacks_to(color, target).as_u128() & pawns;
            }
        }
        if (knights & attacks::knight_pseudo_attacks(target).as_u128()) != 0 {
            attackers |= attacks::knight_to_attacks(target, occupied).as_u128() & knights;
        }
        if (rooks & rook_lines) != 0 {
            attackers |= attacks::rook_attacks(target, occupied).as_u128() & rooks;
        }
        if (cannons & rook_lines) != 0 {
            attackers |= attacks::cannon_attacks(target, occupied).as_u128() & cannons;
        }
        if (bishops & attacks::bishop_pseudo_attacks(target).as_u128()) != 0 {
            attackers |= attacks::bishop_attacks(target, occupied).as_u128() & bishops;
        }
        if advisors != 0 {
            attackers |= attacks::advisor_attacks(target).as_u128() & advisors;
        }
        if kings != 0 {
            attackers |= attacks::king_attacks(target).as_u128() & kings;
        }
        attackers
    }

    fn least_valuable_legal_attacker(
        &self,
        attackers: PieceBitboard,
        side: Color,
        target: Square,
        occupied: PieceBitboard,
    ) -> Option<(PieceKind, Square)> {
        const ORDER: [PieceKind; 7] = [
            PieceKind::Pawn,
            PieceKind::Advisor,
            PieceKind::Bishop,
            PieceKind::Knight,
            PieceKind::Cannon,
            PieceKind::Rook,
            PieceKind::King,
        ];

        for kind in ORDER {
            let mut pieces = attackers & self.piece_bitboard(side, kind);
            while pieces != 0 {
                let from = Square::from_index(pieces.trailing_zeros() as u8);
                pieces &= pieces - 1;
                let remaining = occupied & !square_bb(from);
                let after = attacks::Bitboard::from_u128(remaining);
                let king = if kind == PieceKind::King {
                    target
                } else {
                    self.king_sq[side.index()]
                };
                // The target now holds our recapturer, not its original piece.
                // All other surviving pieces retain their original squares.
                let enemies = self.occupied_by_color[side.opposite().index()]
                    & remaining
                    & !square_bb(target);
                if !self.king_attacked_by_remaining(king, side.opposite(), after, enemies) {
                    return Some((kind, from));
                }
            }
        }
        None
    }

    fn king_attacked_by_remaining(
        &self,
        king: Square,
        enemy: Color,
        occupied: attacks::Bitboard,
        remaining: PieceBitboard,
    ) -> bool {
        // SEE removes pieces without updating the position's piece bitboards.
        // Prefilter sliding/leaper checks against small pseudo-attack masks to
        // avoid L3 cache misses into the large magic tables.
        let pawns = self.piece_bitboard(enemy, PieceKind::Pawn) & remaining;
        if pawns != 0 && attacks::pawn_attacks_to(enemy, king).as_u128() & pawns != 0 {
            return true;
        }
        let rook_lines = attacks::rook_pseudo_attacks(king).as_u128();
        let rooks_and_king = (self.piece_bitboard(enemy, PieceKind::Rook)
            | self.piece_bitboard(enemy, PieceKind::King))
            & remaining;
        if (rooks_and_king & rook_lines) != 0
            && attacks::rook_attacks(king, occupied).as_u128() & rooks_and_king != 0
        {
            return true;
        }
        let cannons = self.piece_bitboard(enemy, PieceKind::Cannon) & remaining;
        if (cannons & rook_lines) != 0
            && attacks::cannon_attacks(king, occupied).as_u128() & cannons != 0
        {
            return true;
        }
        let knights = self.piece_bitboard(enemy, PieceKind::Knight) & remaining;
        if (knights & attacks::knight_pseudo_attacks(king).as_u128()) != 0
            && attacks::knight_to_attacks(king, occupied).as_u128() & knights != 0
        {
            return true;
        }
        let own_side = enemy.opposite().index();
        let bishops =
            self.piece_bitboard(enemy, PieceKind::Bishop) & remaining & HALF_BOARD_MASK[own_side];
        if (bishops & attacks::bishop_pseudo_attacks(king).as_u128()) != 0
            && attacks::bishop_attacks(king, occupied).as_u128() & bishops != 0
        {
            return true;
        }
        let advisors =
            self.piece_bitboard(enemy, PieceKind::Advisor) & remaining & PALACE_MASK[own_side];
        advisors != 0 && attacks::advisor_attacks(king).as_u128() & advisors != 0
    }

    #[cfg(test)]
    fn is_square_attacked_after_move(
        &self,
        target: Square,
        by: Color,
        mv: Move,
        moved: Piece,
    ) -> bool {
        for index in 0..BOARD_LEN {
            let from = Square::from_index(index as u8);
            let Some(piece) = self.piece_at_after_move(from, mv, moved) else {
                continue;
            };
            if piece.color != by {
                continue;
            }
            if self.piece_attacks_square_after_move(piece, from, target, mv, moved) {
                return true;
            }
        }
        false
    }

    #[cfg(test)]
    fn is_king_attacked_after_own_move(&self, target: Square, by: Color, mv: Move) -> bool {
        let moved = self.piece_at(mv.from()).expect("legal move piece");
        self.is_square_attacked_after_move_by_bitboards(target, by, mv, moved)
    }

    fn is_square_attacked_after_move_by_bitboards(
        &self,
        target: Square,
        by: Color,
        mv: Move,
        moved: Piece,
    ) -> bool {
        let from_bb = attacks::Bitboard::from_square(mv.from());
        let to_bb = attacks::Bitboard::from_square(mv.to());
        let occupied = (self.occupied & !from_bb) | to_bb;
        let from_piece_bb = square_bb(mv.from());
        let to_piece_bb = square_bb(mv.to());
        let target_side = by.opposite().index();
        let rook_lines = attacks::rook_pseudo_attacks(target).as_u128();

        if moved.color != by {
            // Fast path (`is_pseudo_legal_move_legal`): `moved` is our piece,
            // so `by`'s bitboards only lose a captured piece at `mv.to()` (if any).
            let not_to = !to_piece_bb;
            let pawns = self.piece_bitboard(by, PieceKind::Pawn) & not_to;
            if pawns != 0 && (attacks::pawn_attacks_to(by, target).as_u128() & pawns) != 0 {
                return true;
            }
            let knights = self.piece_bitboard(by, PieceKind::Knight) & not_to;
            if (knights & attacks::knight_pseudo_attacks(target).as_u128()) != 0
                && (attacks::knight_to_attacks(target, occupied).as_u128() & knights) != 0
            {
                return true;
            }
            let kings = self.piece_bitboard(by, PieceKind::King) & not_to;
            let rooks_or_flying = (self.piece_bitboard(by, PieceKind::Rook) & not_to) | kings;
            if (rooks_or_flying & rook_lines) != 0
                && (attacks::rook_attacks(target, occupied).as_u128() & rooks_or_flying) != 0
            {
                return true;
            }
            let cannons = self.piece_bitboard(by, PieceKind::Cannon) & not_to;
            if (cannons & rook_lines) != 0
                && (attacks::cannon_attacks(target, occupied).as_u128() & cannons) != 0
            {
                return true;
            }
            if kings != 0 && (attacks::king_attacks(target).as_u128() & kings) != 0 {
                return true;
            }
            let bishops =
                self.piece_bitboard(by, PieceKind::Bishop) & not_to & HALF_BOARD_MASK[target_side];
            if bishops != 0
                && (bishops & attacks::bishop_pseudo_attacks(target).as_u128()) != 0
                && (attacks::bishop_attacks(target, occupied).as_u128() & bishops) != 0
            {
                return true;
            }
            let advisors =
                self.piece_bitboard(by, PieceKind::Advisor) & not_to & PALACE_MASK[target_side];
            return advisors != 0 && (attacks::advisor_attacks(target).as_u128() & advisors) != 0;
        }

        // `moved.color == by` (`gives_check` / quiet checks): only `moved.kind` changes.
        let moved_bb = |kind: PieceKind| -> PieceBitboard {
            let bb = self.piece_bitboard(by, kind);
            if moved.kind == kind {
                (bb & !from_piece_bb) | to_piece_bb
            } else {
                bb
            }
        };

        let pawns = moved_bb(PieceKind::Pawn);
        if pawns != 0 && (attacks::pawn_attacks_to(by, target).as_u128() & pawns) != 0 {
            return true;
        }
        let knights = moved_bb(PieceKind::Knight);
        if (knights & attacks::knight_pseudo_attacks(target).as_u128()) != 0
            && (attacks::knight_to_attacks(target, occupied).as_u128() & knights) != 0
        {
            return true;
        }
        let rooks = moved_bb(PieceKind::Rook);
        let kings = moved_bb(PieceKind::King);
        let target_is_enemy_king = mv.to() != target && self.king_sq[target_side] == target;
        let rooks_or_flying = if target_is_enemy_king {
            rooks | kings
        } else {
            rooks
        };
        if (rooks_or_flying & rook_lines) != 0
            && (attacks::rook_attacks(target, occupied).as_u128() & rooks_or_flying) != 0
        {
            return true;
        }
        let cannons = moved_bb(PieceKind::Cannon);
        if (cannons & rook_lines) != 0
            && (attacks::cannon_attacks(target, occupied).as_u128() & cannons) != 0
        {
            return true;
        }
        if kings != 0 && (attacks::king_attacks(target).as_u128() & kings) != 0 {
            return true;
        }
        let bishops = moved_bb(PieceKind::Bishop)
            & if target_is_enemy_king {
                HALF_BOARD_MASK[target_side]
            } else {
                !0_u128
            };
        if bishops != 0
            && (bishops & attacks::bishop_pseudo_attacks(target).as_u128()) != 0
            && (attacks::bishop_attacks(target, occupied).as_u128() & bishops) != 0
        {
            return true;
        }
        let advisors = moved_bb(PieceKind::Advisor)
            & if target_is_enemy_king {
                PALACE_MASK[target_side]
            } else {
                !0_u128
            };
        advisors != 0 && (attacks::advisor_attacks(target).as_u128() & advisors) != 0
    }

    fn piece_attacks_square(&self, piece: Piece, from: Square, target: Square) -> bool {
        match piece.kind {
            PieceKind::Rook => self.rook_attacks(from, target),
            PieceKind::Advisor => {
                target.in_palace(piece.color)
                    && DIAGONAL_STEPS
                        .iter()
                        .any(|&(df, dr)| from.offset(df, dr) == Some(target))
            }
            PieceKind::Cannon => self.cannon_attacks(from, target),
            PieceKind::Pawn => {
                from.offset(0, piece.color.forward()) == Some(target)
                    || (from.crossed_river(piece.color)
                        && (from.offset(-1, 0) == Some(target)
                            || from.offset(1, 0) == Some(target)))
            }
            PieceKind::Knight => KNIGHT_MOVES.iter().any(|&(df, dr, lf, lr)| {
                from.offset(lf, lr)
                    .filter(|leg| self.board[leg.index()].is_none())
                    .and_then(|_| from.offset(df, dr))
                    == Some(target)
            }),
            PieceKind::Bishop => BISHOP_MOVES.iter().any(|&(df, dr, ef, er)| {
                from.offset(ef, er)
                    .filter(|eye| self.board[eye.index()].is_none())
                    .and_then(|_| from.offset(df, dr))
                    .filter(|sq| sq.on_own_side(piece.color))
                    == Some(target)
            }),
            PieceKind::King => {
                (target.in_palace(piece.color)
                    && LINE_DIRS
                        .iter()
                        .any(|&(df, dr)| from.offset(df, dr) == Some(target)))
                    || (from.file() == target.file()
                        && self.clear_line(from, target)
                        && self.board[target.index()]
                            == Some(Piece::new(piece.color.opposite(), PieceKind::King)))
            }
        }
    }

    fn piece_can_move_to_square(&self, piece: Piece, from: Square, target: Square) -> bool {
        let target_bit = square_bb(target);
        match piece.kind {
            PieceKind::Pawn => {
                (attacks::pawn_attacks(piece.color, from).as_u128() & target_bit) != 0
            }
            PieceKind::Advisor => (attacks::advisor_attacks(from).as_u128() & target_bit) != 0,
            PieceKind::Bishop => {
                (attacks::bishop_pseudo_attacks(from).as_u128() & target_bit) != 0
                    && (attacks::bishop_attacks(from, self.occupied).as_u128() & target_bit) != 0
            }
            PieceKind::Knight => {
                (attacks::knight_pseudo_attacks(from).as_u128() & target_bit) != 0
                    && (attacks::knight_attacks(from, self.occupied).as_u128() & target_bit) != 0
            }
            PieceKind::Rook => self.rook_attacks(from, target),
            PieceKind::Cannon => {
                self.same_line(from, target)
                    && if self.piece_at(target).is_some() {
                        self.count_between(from, target) == 1
                    } else {
                        self.clear_line(from, target)
                    }
            }
            PieceKind::King => {
                (attacks::king_attacks(from).as_u128() & target_bit) != 0
                    || (from.file() == target.file()
                        && self.clear_line(from, target)
                        && self.board[target.index()]
                            == Some(Piece::new(piece.color.opposite(), PieceKind::King)))
            }
        }
    }

    #[cfg(test)]
    fn piece_attacks_square_after_move(
        &self,
        piece: Piece,
        from: Square,
        target: Square,
        mv: Move,
        moved: Piece,
    ) -> bool {
        match piece.kind {
            PieceKind::Rook => {
                self.same_line(from, target)
                    && self.count_between_after_move(from, target, mv, moved) == 0
            }
            PieceKind::Advisor => {
                target.in_palace(piece.color)
                    && DIAGONAL_STEPS
                        .iter()
                        .any(|&(df, dr)| from.offset(df, dr) == Some(target))
            }
            PieceKind::Cannon => {
                self.same_line(from, target)
                    && self.count_between_after_move(from, target, mv, moved) == 1
            }
            PieceKind::Pawn => {
                from.offset(0, piece.color.forward()) == Some(target)
                    || (from.crossed_river(piece.color)
                        && (from.offset(-1, 0) == Some(target)
                            || from.offset(1, 0) == Some(target)))
            }
            PieceKind::Knight => KNIGHT_MOVES.iter().any(|&(df, dr, lf, lr)| {
                from.offset(lf, lr)
                    .filter(|leg| self.piece_at_after_move(*leg, mv, moved).is_none())
                    .and_then(|_| from.offset(df, dr))
                    == Some(target)
            }),
            PieceKind::Bishop => BISHOP_MOVES.iter().any(|&(df, dr, ef, er)| {
                from.offset(ef, er)
                    .filter(|eye| self.piece_at_after_move(*eye, mv, moved).is_none())
                    .and_then(|_| from.offset(df, dr))
                    .filter(|sq| sq.on_own_side(piece.color))
                    == Some(target)
            }),
            PieceKind::King => {
                (target.in_palace(piece.color)
                    && LINE_DIRS
                        .iter()
                        .any(|&(df, dr)| from.offset(df, dr) == Some(target)))
                    || (from.file() == target.file()
                        && self.count_between_after_move(from, target, mv, moved) == 0
                        && self.piece_at_after_move(target, mv, moved)
                            == Some(Piece::new(piece.color.opposite(), PieceKind::King)))
            }
        }
    }

    #[cfg(test)]
    fn piece_at_after_move(&self, sq: Square, mv: Move, moved: Piece) -> Option<Piece> {
        if sq == mv.from() {
            None
        } else if sq == mv.to() {
            Some(moved)
        } else {
            self.piece_at(sq)
        }
    }

    fn rook_attacks(&self, from: Square, target: Square) -> bool {
        self.same_line(from, target) && self.clear_line(from, target)
    }

    fn cannon_attacks(&self, from: Square, target: Square) -> bool {
        self.same_line(from, target) && self.count_between(from, target) == 1
    }

    fn same_line(&self, from: Square, to: Square) -> bool {
        from.file() == to.file() || from.rank() == to.rank()
    }

    fn clear_line(&self, from: Square, to: Square) -> bool {
        self.count_between(from, to) == 0
    }

    fn count_between(&self, from: Square, to: Square) -> usize {
        if !self.same_line(from, to) {
            return usize::MAX;
        }
        let step_file = (to.file() - from.file()).signum();
        let step_rank = (to.rank() - from.rank()).signum();
        let mut file = from.file() + step_file;
        let mut rank = from.rank() + step_rank;
        let mut count = 0;
        while file != to.file() || rank != to.rank() {
            if let Some(sq) = Square::from_coords(file, rank) {
                if self.board[sq.index()].is_some() {
                    count += 1;
                }
            }
            file += step_file;
            rank += step_rank;
        }
        count
    }

    #[cfg(test)]
    fn count_between_after_move(&self, from: Square, to: Square, mv: Move, moved: Piece) -> usize {
        if !self.same_line(from, to) {
            return usize::MAX;
        }
        let step_file = (to.file() - from.file()).signum();
        let step_rank = (to.rank() - from.rank()).signum();
        let mut file = from.file() + step_file;
        let mut rank = from.rank() + step_rank;
        let mut count = 0;
        while file != to.file() || rank != to.rank() {
            if let Some(sq) = Square::from_coords(file, rank) {
                if self.piece_at_after_move(sq, mv, moved).is_some() {
                    count += 1;
                }
            }
            file += step_file;
            rank += step_rank;
        }
        count
    }
}

fn undo_chase_piece_id_move(ids: &mut [i8; BOARD_LEN], mv: Move) {
    let from = mv.from().index();
    let to = mv.to().index();
    ids[from] = ids[to];
    ids[to] = -1;
}

fn is_chase_victim(attacker: Color, victim: Piece, square: Square) -> bool {
    match victim.kind {
        PieceKind::King => false,
        PieceKind::Pawn => square.on_own_side(attacker),
        _ => true,
    }
}

fn square_bb(square: Square) -> PieceBitboard {
    1_u128 << square.0
}

fn see_piece_value(kind: PieceKind) -> i32 {
    match kind {
        PieceKind::Rook => 1200,
        PieceKind::Advisor => 200,
        PieceKind::Cannon => 600,
        PieceKind::Pawn => 100,
        PieceKind::Knight => 550,
        PieceKind::Bishop => 200,
        PieceKind::King => 0,
    }
}

const HALF_BOARD_MASK: [PieceBitboard; 2] = [(1_u128 << 45) - 1, ((1_u128 << 45) - 1) << 45];
const PALACE_MASK: [PieceBitboard; 2] = [
    0x0000_0000_0000_0000_0000_0000_00E0_7038,
    0x0000_0000_0070_381C_0000_0000_0000_0000,
];
const LINE_DIRS: [(i8, i8); 4] = [(1, 0), (-1, 0), (0, 1), (0, -1)];
const DIAGONAL_STEPS: [(i8, i8); 4] = [(1, 1), (1, -1), (-1, 1), (-1, -1)];
const KNIGHT_MOVES: [(i8, i8, i8, i8); 8] = [
    (1, 2, 0, 1),
    (-1, 2, 0, 1),
    (2, 1, 1, 0),
    (2, -1, 1, 0),
    (1, -2, 0, -1),
    (-1, -2, 0, -1),
    (-2, 1, -1, 0),
    (-2, -1, -1, 0),
];
const BISHOP_MOVES: [(i8, i8, i8, i8); 4] = [
    (2, 2, 1, 1),
    (2, -2, 1, -1),
    (-2, 2, -1, 1),
    (-2, -2, -1, -1),
];

fn zobrist_piece(square: Square, piece: Piece) -> u64 {
    splitmix64(((square.0 as u64) << 8) | piece_code(piece))
}

fn piece_code(piece: Piece) -> u64 {
    1 + (piece.color.index() as u64) * 8 + piece.kind.index() as u64
}

fn zobrist_side() -> u64 {
    0x9e37_79b9_7f4a_7c15
}

fn splitmix64(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e37_79b9_7f4a_7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    x ^ (x >> 31)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn is_square_attacked_by_scan(position: &Position, target: Square, by: Color) -> bool {
        for index in 0..BOARD_LEN {
            let from = Square::from_index(index as u8);
            let Some(piece) = position.board[index] else {
                continue;
            };
            if piece.color != by || !position.piece_attacks_square(piece, from, target) {
                continue;
            }
            return true;
        }
        false
    }

    fn least_attacker_value_by_scan(position: &Position, target: Square, by: Color) -> i32 {
        let mut best = i32::MAX;
        for index in 0..BOARD_LEN {
            let from = Square::from_index(index as u8);
            let Some(piece) = position.board[index] else {
                continue;
            };
            if piece.color != by || !position.piece_attacks_square(piece, from, target) {
                continue;
            }
            best = best.min(see_piece_value(piece.kind));
        }
        if best == i32::MAX { 0 } else { best }
    }

    fn least_attacker_value_after_move_by_scan(
        position: &Position,
        target: Square,
        by: Color,
        mv: Move,
        moved: Piece,
    ) -> i32 {
        let mut best = i32::MAX;
        for index in 0..BOARD_LEN {
            let from = Square::from_index(index as u8);
            let Some(piece) = position.piece_at_after_move(from, mv, moved) else {
                continue;
            };
            if piece.color != by
                || !position.piece_attacks_square_after_move(piece, from, target, mv, moved)
            {
                continue;
            }
            best = best.min(see_piece_value(piece.kind));
        }
        if best == i32::MAX { 0 } else { best }
    }

    #[test]
    fn fen_round_trip() {
        let cases = [
            STARTPOS_FEN,
            "4k4/9/9/9/9/9/9/9/R8/5K3 b - - 17 23",
            "4k4/4a4/4N4/9/9/9/9/9/9/1K7 b - - 4 9",
        ];
        for fen in cases {
            let position = Position::from_fen(fen).unwrap();
            assert_eq!(position.to_fen(), fen);
        }
    }

    #[test]
    fn fen_rejects_invalid_move_counters() {
        assert!(Position::from_fen("4k4/9/9/9/9/9/9/9/9/4K4 w - - x 1").is_err());
        assert!(Position::from_fen("4k4/9/9/9/9/9/9/9/9/4K4 w - - 0 0").is_err());
    }

    #[test]
    fn start_position_has_legal_moves() {
        let position = Position::default();
        assert!(!position.legal_moves().is_empty());
    }

    #[test]
    fn public_do_move_rejects_pseudo_illegal_move() {
        let mut position = Position::default();
        let illegal = Move::new(
            Square::from_coord_text("a0").unwrap(),
            Square::from_coord_text("b1").unwrap(),
        );

        assert!(matches!(
            position.do_move(illegal),
            Err(MoveError::IllegalMove(_))
        ));
        assert_eq!(position.to_fen(), STARTPOS_FEN);
    }

    #[test]
    fn simple_repetition_detects_loss_for_checker() {
        let mut position = Position::from_fen("4k4/9/9/9/9/9/9/9/R8/5K3 w - - 0 1").unwrap();
        for mv in [
            "a1e1", "e9d9", "e1d1", "d9e9", "d1e1", "e9d9", "e1d1", "d9e9",
        ] {
            let legal = position.parse_uci_move(mv).unwrap();
            position.do_move(legal).unwrap();
        }
        assert!(position.is_repetition());
        assert_eq!(position.repetition_result(), RepetitionResult::Lose);
        assert_eq!(position.repetition_outcome(0), None);
        assert_eq!(position.repetition_outcome(9), Some(RepetitionResult::Lose));
    }

    #[test]
    fn single_root_cycle_is_not_immediately_claimable() {
        let mut position = Position::from_fen("3k5/9/9/9/9/9/9/9/9/R4K3 w - - 0 1").unwrap();
        for mv in ["a0a1", "d9e9", "a1a0", "e9d9"] {
            let legal = position.parse_uci_move(mv).unwrap();
            position.do_move(legal).unwrap();
        }
        assert!(position.is_repetition());
        assert_eq!(position.repetition_outcome(0), None);
        assert_eq!(position.repetition_outcome(5), Some(RepetitionResult::Draw));
    }

    #[test]
    fn second_root_cycle_becomes_claimable() {
        let mut position = Position::from_fen("3k5/9/9/9/9/9/9/9/9/R4K3 w - - 0 1").unwrap();
        for mv in [
            "a0a1", "d9e9", "a1a0", "e9d9", "a0a1", "d9e9", "a1a0", "e9d9",
        ] {
            let legal = position.parse_uci_move(mv).unwrap();
            position.do_move(legal).unwrap();
        }
        assert_eq!(position.repetition_outcome(0), Some(RepetitionResult::Draw));
    }

    #[test]
    fn null_move_round_trips_and_resets_repetition_window() {
        let mut position = Position::from_fen("3k5/9/9/9/9/9/9/9/9/R4K3 w - - 0 1").unwrap();
        for mv in ["a0a1", "d9e9", "a1a0", "e9d9"] {
            let legal = position.parse_uci_move(mv).unwrap();
            position.do_move(legal).unwrap();
        }

        let before_fen = position.to_fen();
        assert_eq!(position.repetition_lookback_limit(), 4);
        assert_eq!(position.repetition_outcome(5), Some(RepetitionResult::Draw));

        position.do_null_move();
        assert_eq!(position.repetition_lookback_limit(), 0);
        assert_eq!(position.repetition_outcome(5), None);

        assert!(position.undo_null_move());
        assert_eq!(position.to_fen(), before_fen);
        assert_eq!(position.repetition_lookback_limit(), 4);
        assert_eq!(position.repetition_outcome(5), Some(RepetitionResult::Draw));
    }

    #[test]
    fn reported_loop_classification_does_not_blame_king_shuffle() {
        let mut position =
            Position::from_fen("C2k1ab2/6n2/b2ac4/3N4p/9/2P6/P7P/3C5/4A4/2BA1K3 w - - 3 2")
                .unwrap();
        for mv in [
            "a9f9", "e7i7", "f9f3", "d9e9", "d6f7", "e9e8", "d2e2", "g8f6", "f7g9", "e8e9", "g9f7",
            "e9e8", "f7d6", "e8e9", "d6f7", "e9e8", "f7d6", "e8e9", "d6f7", "e9e8", "f7d6", "e8e9",
            "d6f7", "e9e8", "f7d6", "e8e9", "d6f7", "e9e8", "f7d6",
        ] {
            let legal = position.parse_uci_move(mv).unwrap();
            position.do_move(legal).unwrap();
        }
        assert!(position.is_repetition());
        assert_ne!(position.repetition_result(), RepetitionResult::Lose);
    }

    #[test]
    fn rook_chase_loop_makes_side_to_move_win() {
        let mut position =
            Position::from_fen("3a1kb2/3Ra4/4b4/p5r1p/9/4P1C2/P7P/8B/4c4/2BK5 w - - 0 2").unwrap();
        for mv in ["d8d1", "e1e3", "d1d3", "e3e1", "d3d1"] {
            let legal = position.parse_uci_move(mv).unwrap();
            position.do_move(legal).unwrap();
        }
        assert!(position.is_repetition());
        assert_eq!(position.repetition_result(), RepetitionResult::Win);
    }

    #[test]
    fn knight_loop_is_not_mistaken_for_perpetual_chase() {
        let mut position =
            Position::from_fen("3a1k3/4a4/4b3b/2n6/8P/P1B1N2C1/5p1c1/3K1A3/9/5A3 w - - 16 1")
                .unwrap();
        for mv in ["e4d6", "c6d4", "d6e4", "d4c6"] {
            let legal = position.parse_uci_move(mv).unwrap();
            position.do_move(legal).unwrap();
        }
        assert!(position.is_repetition());
        assert_ne!(position.repetition_result(), RepetitionResult::Lose);
        assert_eq!(position.repetition_outcome(0), None);
    }

    #[test]
    fn see_recapture_legality_matches_make_unmake() {
        let mut checked = 0;
        for seed in 0..16 {
            let mut position = Position::default();
            for turn in 0..96 {
                for capture in position.legal_captures() {
                    let target = capture.to();
                    let mut trial = position.clone();
                    trial.do_move(capture).unwrap();
                    let mut occupied = position.occupied.as_u128() & !square_bb(capture.from());
                    loop {
                        let side = trial.side_to_move;
                        let candidates = position
                            .attackers_to_bitboard(target, attacks::Bitboard::from_u128(occupied))
                            & position.occupied_by_color[side.index()]
                            & occupied;
                        let chosen = position
                            .least_valuable_legal_attacker(candidates, side, target, occupied);
                        let legal = trial
                            .legal_captures()
                            .into_iter()
                            .filter(|mv| mv.to() == target)
                            .collect::<Vec<_>>();
                        let cheapest = legal.iter().min_by_key(|mv| {
                            let kind = trial.piece_at(mv.from()).unwrap().kind;
                            let rank = match kind {
                                PieceKind::Pawn => 0,
                                PieceKind::Advisor => 1,
                                PieceKind::Bishop => 2,
                                PieceKind::Knight => 3,
                                PieceKind::Cannon => 4,
                                PieceKind::Rook => 5,
                                PieceKind::King => 6,
                            };
                            (rank, mv.from().index())
                        });
                        assert_eq!(
                            chosen.map(|(_, from)| from),
                            cheapest.map(|mv| mv.from()),
                            "{} target={}",
                            trial.to_fen(),
                            target.coord()
                        );
                        checked += 1;
                        let Some((_, from)) = chosen else {
                            assert!(
                                legal.is_empty(),
                                "{} target={}",
                                trial.to_fen(),
                                target.coord()
                            );
                            break;
                        };
                        let mv = Move::new(from, target);
                        assert!(legal.contains(&mv), "{} move={}", trial.to_fen(), mv.uci());
                        trial.do_move(mv).unwrap();
                        occupied &= !square_bb(from);
                    }
                }
                let moves = position.legal_moves();
                if moves.is_empty() {
                    break;
                }
                position
                    .do_move(moves[(turn * 37 + seed * 101 + 11) % moves.len()])
                    .unwrap();
            }
        }
        assert!(checked > 1_000);
    }

    #[test]
    fn see_excludes_pinned_recaptures() {
        let mut position =
            Position::from_fen("4k4/2pR5/c1b1n4/3P5/4R4/9/9/9/9/3K5 w - - 0 1").unwrap();
        let mv = position.parse_uci_move("d8c8").unwrap();
        position.do_move(mv).unwrap();
        assert!(position.parse_uci_move("e7c8").is_err());
        position.undo_move();
        assert_eq!(position.see_legal_capture(mv), 100);
    }

    #[test]
    fn see_detects_losing_exchange() {
        let position = Position::from_fen("3k5/9/9/9/9/9/9/r8/p8/R3K4 w - - 0 1").unwrap();
        let mv = position.parse_uci_move("a0a1").unwrap();
        assert!(position.see(mv) < 0);
        assert!(!position.see_sign(mv, 0));
    }

    #[test]
    fn see_handles_changing_cannon_screens() {
        for (fen, expected, recapture) in [
            ("5k3/9/9/9/9/4p4/9/4R4/9/3Kc4 w - - 0 1", 100, None),
            (
                "5k3/9/9/9/9/4p4/9/4R4/4p4/3Kc4 w - - 0 1",
                -1100,
                Some("e0e4"),
            ),
        ] {
            let mut position = Position::from_fen(fen).unwrap();
            let mv = position.parse_uci_move("e2e4").unwrap();
            let score = position.see_legal_capture(mv);
            let non_losing = position.see_sign_legal_capture(mv, 0);

            position.do_move(mv).unwrap();
            let replies = position
                .legal_captures()
                .into_iter()
                .filter(|reply| reply.to() == mv.to())
                .map(Move::uci)
                .collect::<Vec<_>>();
            assert_eq!(replies, recapture.into_iter().collect::<Vec<_>>(), "{fen}");
            assert_eq!(score, expected, "{fen}");
            assert_eq!(non_losing, expected >= 0, "{fen}");
        }
    }

    #[test]
    fn see_reveals_knight_when_its_leg_moves() {
        let mut position = Position::from_fen("4k4/9/9/9/9/9/9/9/4p4/2nA1K3 w - - 0 1").unwrap();
        let mv = position.parse_uci_move("d0e1").unwrap();
        assert_eq!(position.see_legal_capture(mv), -100);
        assert!(!position.see_sign_legal_capture(mv, 0));

        position.do_move(mv).unwrap();
        let replies = position
            .legal_captures()
            .into_iter()
            .filter(|reply| reply.to() == mv.to())
            .map(Move::uci)
            .collect::<Vec<_>>();
        assert_eq!(replies, ["c0e1"]);
    }

    #[test]
    fn see_sign_accepts_obvious_non_losing_capture() {
        let position = Position::from_fen("3k5/9/9/9/9/9/9/9/r8/R3K4 w - - 0 1").unwrap();
        let mv = position.parse_uci_move("a0a1").unwrap();
        assert!(position.see(mv) >= 0);
        assert!(position.see_sign(mv, 0));
    }

    #[test]
    fn see_sign_matches_full_see_on_deterministic_captures() {
        let mut position = Position::default();
        for step in 0..48 {
            for mv in position.legal_captures() {
                assert_eq!(
                    position.see_sign(mv, 0),
                    position.see(mv) >= 0,
                    "fen={} move={}",
                    position.to_fen(),
                    mv.uci()
                );
            }
            let moves = position.legal_moves();
            let mv = moves[(step * 37 + 11) % moves.len()];
            position.do_move(mv).unwrap();
        }
    }

    #[test]
    fn pawn_hash_round_trips_through_move_and_undo() {
        let mut position = Position::default();
        let before = position.pawn_hash();
        let mv = position.parse_uci_move("a3a4").unwrap();
        position.do_move(mv).unwrap();
        assert_ne!(position.pawn_hash(), before);
        position.undo_move();
        assert_eq!(position.pawn_hash(), before);
    }

    fn assert_gives_check_matches_reference(position: &mut Position) {
        let moves = position.generate_legal_moves_mut(false);
        for mv in moves {
            let moved = position.piece_at(mv.from()).expect("move piece");
            let target = position.king_sq[moved.color.opposite().index()];
            let reference = position.is_square_attacked_after_move(target, moved.color, mv, moved);
            assert_eq!(
                position.gives_check(mv),
                reference,
                "fen={} move={}",
                position.to_fen(),
                mv.uci()
            );
        }
    }

    fn assert_attacked_squares_match_reference(position: &Position) {
        for index in 0..BOARD_LEN {
            let target = Square::from_index(index as u8);
            for by in Color::ALL {
                assert_eq!(
                    position.is_square_attacked(target, by),
                    is_square_attacked_by_scan(position, target, by),
                    "fen={} target={} by={by:?}",
                    position.to_fen(),
                    target.coord(),
                );
            }
        }
    }

    fn assert_least_attackers_match_reference(position: &Position) {
        for index in 0..BOARD_LEN {
            let target = Square::from_index(index as u8);
            for by in Color::ALL {
                let reference = least_attacker_value_by_scan(position, target, by);
                assert_eq!(
                    position.least_attacker_value(target, by),
                    reference,
                    "fen={} target={} by={by:?}",
                    position.to_fen(),
                    target.coord(),
                );
                if position.piece_at(target) != Some(Piece::new(by, PieceKind::Rook)) {
                    for threshold in [80, 200, 220, 550, 640, 1200] {
                        assert_eq!(
                            position.has_attacker_below(target, by, threshold),
                            reference != 0 && reference < threshold,
                            "has_attacker_below fen={} target={} by={by:?} threshold={threshold}",
                            position.to_fen(),
                            target.coord(),
                        );
                    }
                }
            }
        }
    }

    fn assert_least_attackers_after_move_match_reference(position: &Position) {
        let mut pseudo = MoveList::new();
        position.generate_pseudo_moves(false, &mut pseudo);
        for mv in pseudo {
            let Some(moved) = position.piece_at(mv.from()) else {
                continue;
            };
            let is_quiet = position.piece_at(mv.to()).is_none();
            let targets = [
                mv.from(),
                mv.to(),
                position.king_sq[Color::White.index()],
                position.king_sq[Color::Black.index()],
            ];
            for target in targets {
                for by in Color::ALL {
                    let reference =
                        least_attacker_value_after_move_by_scan(position, target, by, mv, moved);
                    assert_eq!(
                        position.least_attacker_value_after_move(target, by, mv),
                        reference,
                        "fen={} move={} target={} by={by:?}",
                        position.to_fen(),
                        mv.uci(),
                        target.coord(),
                    );
                    if is_quiet
                        && target == mv.to()
                        && moved.kind != PieceKind::King
                        && by == moved.color.opposite()
                    {
                        for threshold in [80, 200, 220, 550, 640, 1200] {
                            assert_eq!(
                                position.has_attacker_below_after_quiet(target, by, mv, threshold),
                                reference != 0 && reference < threshold,
                                "has_attacker_below_after_quiet fen={} move={} threshold={threshold}",
                                position.to_fen(),
                                mv.uci(),
                            );
                        }
                    }
                }
            }
        }
    }

    fn sorted_raw_moves(moves: impl IntoIterator<Item = Move>) -> Vec<u16> {
        let mut moves = moves.into_iter().map(Move::raw).collect::<Vec<_>>();
        moves.sort_unstable();
        moves
    }

    fn reference_legal_moves(position: &Position, captures_only: bool) -> Vec<Move> {
        let mut trial = position.clone();
        let mut pseudo = MoveList::new();
        trial.generate_pseudo_moves(captures_only, &mut pseudo);
        let mover = trial.side_to_move;
        let mut legal = Vec::new();
        for mv in pseudo {
            if trial.do_move_internal(mv, Some(false)).is_ok() {
                if !trial.is_in_check(mover) {
                    legal.push(mv);
                }
                trial.undo_move();
            }
        }
        legal
    }

    fn assert_legal_moves_match_make_unmake(position: &mut Position) {
        for captures_only in [false, true] {
            let expected = sorted_raw_moves(reference_legal_moves(position, captures_only));
            let actual = sorted_raw_moves(position.generate_legal_moves_mut(captures_only));
            if !captures_only {
                assert_eq!(position.has_legal_moves(), !expected.is_empty());
            }
            assert_eq!(
                actual,
                expected,
                "fen={} captures_only={captures_only}",
                position.to_fen()
            );
        }
    }

    fn assert_fast_own_king_attack_matches_reference(position: &Position) {
        let mut pseudo = MoveList::new();
        position.generate_pseudo_moves(false, &mut pseudo);
        for mv in pseudo {
            let Some(moved) = position.piece_at(mv.from()) else {
                continue;
            };
            if moved.color != position.side_to_move() {
                continue;
            }
            if position
                .piece_at(mv.to())
                .is_some_and(|target| target.color == position.side_to_move())
            {
                continue;
            }
            if !position.piece_can_move_to_square(moved, mv.from(), mv.to()) {
                continue;
            }
            let king_square = if moved.kind == PieceKind::King {
                mv.to()
            } else {
                position.king_sq[moved.color.index()]
            };
            let by = moved.color.opposite();
            assert_eq!(
                position.is_king_attacked_after_own_move(king_square, by, mv),
                position.is_square_attacked_after_move(king_square, by, mv, moved),
                "fen={} move={}",
                position.to_fen(),
                mv.uci()
            );
        }
    }

    #[test]
    fn quiet_check_generator_matches_full_legal_filter() {
        for seed in 0..8 {
            let mut position = Position::default();
            for turn in 0..80 {
                let mut expected: Vec<u16> = position
                    .legal_moves()
                    .into_iter()
                    .filter(|&mv| position.piece_at(mv.to()).is_none() && position.gives_check(mv))
                    .map(Move::raw)
                    .collect();
                expected.sort_unstable();
                let mut actual: Vec<u16> = position
                    .generate_legal_quiet_checks_mut()
                    .into_iter()
                    .map(Move::raw)
                    .collect();
                actual.sort_unstable();
                assert_eq!(actual, expected, "fen={}", position.to_fen());

                let moves = position.legal_moves();
                if moves.is_empty() {
                    break;
                }
                position
                    .do_move(moves[(turn * 43 + seed * 97 + 7) % moves.len()])
                    .unwrap();
            }
        }
    }

    #[test]
    fn legal_move_filter_matches_make_unmake_reference() {
        for fen in [
            STARTPOS_FEN,
            "4k4/3R5/9/4P4/9/9/9/5K3/9/9 w - - 0 1",
            "3a1kb2/3Ra4/4b4/p5r1p/9/4P1C2/P7P/8B/4c4/2BK5 w - - 0 2",
            "3a1k3/4a4/4b3b/2n6/8P/P1B1N2C1/5p1c1/3K1A3/9/5A3 w - - 16 1",
            "C2k1ab2/6n2/b2ac4/3N4p/9/2P6/P7P/3C5/4A4/2BA1K3 w - - 3 2",
        ] {
            let mut position = Position::from_fen(fen).unwrap();
            assert_fast_own_king_attack_matches_reference(&position);
            assert_least_attackers_match_reference(&position);
            assert_least_attackers_after_move_match_reference(&position);
            assert_legal_moves_match_make_unmake(&mut position);
        }
    }

    #[test]
    fn legal_move_filter_matches_reference_on_deterministic_playouts() {
        let mut position = Position::default();
        for step in 0..48 {
            assert_fast_own_king_attack_matches_reference(&position);
            assert_least_attackers_match_reference(&position);
            assert_least_attackers_after_move_match_reference(&position);
            assert_legal_moves_match_make_unmake(&mut position);
            let moves = position.legal_moves();
            let mv = moves[(step * 37 + 11) % moves.len()];
            position.do_move(mv).unwrap();
        }
        assert_fast_own_king_attack_matches_reference(&position);
        assert_least_attackers_match_reference(&position);
        assert_least_attackers_after_move_match_reference(&position);
        assert_legal_moves_match_make_unmake(&mut position);
    }

    #[test]
    fn gives_check_matches_reference_on_known_positions() {
        for fen in [
            STARTPOS_FEN,
            "4k4/3R5/9/4P4/9/9/9/5K3/9/9 w - - 0 1",
            "3a1kb2/3Ra4/4b4/p5r1p/9/4P1C2/P7P/8B/4c4/2BK5 w - - 0 2",
            "3a1k3/4a4/4b3b/2n6/8P/P1B1N2C1/5p1c1/3K1A3/9/5A3 w - - 16 1",
            "C2k1ab2/6n2/b2ac4/3N4p/9/2P6/P7P/3C5/4A4/2BA1K3 w - - 3 2",
        ] {
            let mut position = Position::from_fen(fen).unwrap();
            assert_attacked_squares_match_reference(&position);
            assert_gives_check_matches_reference(&mut position);
        }
    }

    #[test]
    fn gives_check_matches_reference_on_deterministic_playouts() {
        let mut position = Position::default();
        for step in 0..48 {
            assert_attacked_squares_match_reference(&position);
            assert_gives_check_matches_reference(&mut position);
            let moves = position.legal_moves();
            let mv = moves[(step * 37 + 11) % moves.len()];
            position.do_move(mv).unwrap();
        }
        assert_attacked_squares_match_reference(&position);
        assert_gives_check_matches_reference(&mut position);
    }
}
