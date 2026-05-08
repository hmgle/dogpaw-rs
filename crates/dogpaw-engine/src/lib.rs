mod attacks;
pub mod board;
pub mod nnue;
pub mod options;
pub mod search;

pub use board::{
    Color, EvalDetails, Move, MoveError, Piece, PieceKind, Position, RepetitionResult,
    STARTPOS_FEN, SearchPosition, Square,
};
pub use nnue::{NnueError, NnueNetwork, NnueStatus, NnueTrace};
pub use options::{OptionDefinition, OptionKind, Options};
pub use search::{MATE, MATE_SCORE, SearchLimits, SearchReport, SearchStopper, Searcher};

pub fn warmup_attack_tables() {
    attacks::warmup();
}
