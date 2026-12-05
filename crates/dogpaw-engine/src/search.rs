use std::cmp::Reverse;
use std::mem::size_of;
use std::sync::atomic::{
    AtomicBool, AtomicI32, AtomicU8, AtomicU64, AtomicUsize, Ordering as AtomicOrdering,
};
use std::sync::{Arc, OnceLock};
use std::thread;
use std::time::Duration;

use parking_lot::Mutex;
use smallvec::SmallVec;

#[cfg(not(target_arch = "wasm32"))]
use std::time::Instant;

use crate::board::{
    BOARD_LEN, Color, EvalDetails, Move, MoveList, Piece, PieceKind, Position, RepetitionResult,
    Square,
};
use crate::nnue::{DEFAULT_NNUE_FILE_NAME, NnueError, NnueNetwork, NnueStatus, NnueTrace};
use crate::options::Options;

const INF: i32 = 30_000;
pub const MATE: i32 = 29_000;
pub const MATE_SCORE: i32 = MATE - 1_000;
const MAX_KILLER_PLY: usize = 128;
const MAX_HISTORY: i32 = 16_384;
const MAX_CORRECTION: i32 = 1_024;
const CORRECTION_HISTORY_SIZE: usize = 16_384;
const LOW_PLY_HISTORY_SIZE: usize = 6;
const PAWN_HISTORY_SIZE: usize = 512;
const TT_CLUSTER_SIZE: usize = 4;
const TT_SHARD_COUNT: usize = 64;
const TT_EXACT_REPLACE_DEPTH_MARGIN: i16 = 2;
const ENABLE_SINGULAR_EXTENSION: bool = true;
const TT_QSEARCH_NO_CHECKS_DEPTH: i16 = -1;
const TT_QSEARCH_CHECKS_DEPTH: i16 = 0;
const QSEARCH_CHECK_BUDGET: u8 = 1;
const QSEARCH_MAX_QUIET_CHECKS: usize = 8;
const NNUE_ENTERTAINMENT_NPM_DELTA: i32 = 44;
const MAX_SEARCH_DEPTH: u8 = (MAX_KILLER_PLY - 1) as u8;
const NODE_FLUSH_INTERVAL: u64 = 1_024;
// Search depth and the number of searched moves are both bounded by the
// engine's 128-ply search buffers.
const LMR_TABLE_SIZE: usize = 128;
type PvLine = SmallVec<[Move; 128]>;

pub type Reporter = Arc<dyn Fn(SearchReport) + Send + Sync + 'static>;

#[cfg(target_arch = "wasm32")]
#[derive(Debug, Clone, Copy)]
struct Instant {
    millis: f64,
}

#[cfg(target_arch = "wasm32")]
impl Instant {
    fn now() -> Self {
        Self {
            millis: js_sys::Date::now(),
        }
    }

    fn elapsed(&self) -> Duration {
        let elapsed_millis = (js_sys::Date::now() - self.millis).max(0.0);
        Duration::from_secs_f64(elapsed_millis / 1000.0)
    }
}

#[derive(Clone, Default)]
pub struct SearchLimits {
    pub depth: Option<u8>,
    pub nodes: Option<u64>,
    pub move_time: Option<Duration>,
    pub white_time: Option<Duration>,
    pub black_time: Option<Duration>,
    pub white_inc: Option<Duration>,
    pub black_inc: Option<Duration>,
    pub moves_to_go: Option<u32>,
    pub infinite: bool,
    pub ponder: bool,
    pub ban_moves: Vec<Move>,
    pub reporter: Option<Reporter>,
}

#[derive(Debug, Clone)]
pub struct SearchReport {
    pub best_move: Move,
    pub ponder_move: Move,
    pub score: i32,
    pub depth: u8,
    pub seldepth: u8,
    pub nodes: u64,
    pub nps: u64,
    pub hashfull: u16,
    pub tthits: u64,
    pub qnodes: u64,
    pub beta_cuts: u64,
    pub time: Duration,
    pub pv: Vec<Move>,
    pub pv_index: usize,
}

#[derive(Clone, Default)]
pub struct SearchStopper {
    stopped: Arc<AtomicBool>,
}

impl SearchStopper {
    pub fn stop(&self) {
        self.stopped.store(true, AtomicOrdering::Relaxed);
    }

    pub fn is_stopped(&self) -> bool {
        self.stopped.load(AtomicOrdering::Relaxed)
    }
}

#[derive(Debug, Clone, Copy, Default)]
enum Bound {
    #[default]
    Upper,
    Lower,
    Exact,
}

#[derive(Debug, Clone, Copy, Default)]
struct TTEntry {
    key: u64,
    depth: i16,
    score: i32,
    eval: i32,
    best_move: Move,
    bound: Bound,
    age: u8,
    has_eval: bool,
}

const TT_NO_EVAL: i16 = i16::MIN;

#[repr(C)]
#[derive(Debug, Default)]
struct AtomicTTEntry {
    key_xor_data: AtomicU64,
    data: AtomicU64,
}

impl AtomicTTEntry {
    #[inline(always)]
    fn load_for_key(&self, key: u64) -> Option<TTEntry> {
        let data = self.data.load(AtomicOrdering::Relaxed);
        let key_xor = self.key_xor_data.load(AtomicOrdering::Relaxed);
        if (key_xor ^ data) != key {
            return None;
        }
        Some(unpack_tt_entry(key, data))
    }

    #[inline(always)]
    fn load(&self) -> Option<TTEntry> {
        let data = self.data.load(AtomicOrdering::Relaxed);
        let key_xor = self.key_xor_data.load(AtomicOrdering::Relaxed);
        let key = key_xor ^ data;
        if key == 0 {
            return None;
        }
        Some(unpack_tt_entry(key, data))
    }

    #[inline(always)]
    fn store(&self, entry: TTEntry) {
        let data = pack_tt_entry(entry);
        self.data.store(data, AtomicOrdering::Relaxed);
        self.key_xor_data
            .store(entry.key ^ data, AtomicOrdering::Relaxed);
    }

    fn clear(&self) {
        self.data.store(0, AtomicOrdering::Relaxed);
        self.key_xor_data.store(0, AtomicOrdering::Relaxed);
    }
}

#[repr(align(64))]
#[derive(Debug, Default)]
struct TTCluster {
    entries: [AtomicTTEntry; TT_CLUSTER_SIZE],
}

#[derive(Debug)]
struct SharedTranspositionTable {
    clusters: Vec<TTCluster>,
    cluster_mask: usize,
}

impl SharedTranspositionTable {
    fn new(hash_mb: usize) -> Self {
        let bytes = hash_mb.max(1) * 1024 * 1024;
        let entry_size = size_of::<TTCluster>().max(1);
        let mut count = (bytes / entry_size).max(TT_SHARD_COUNT);
        count = round_down_power_of_two(count);
        count = count.max(TT_SHARD_COUNT);
        let clusters = (0..count).map(|_| TTCluster::default()).collect();
        Self {
            clusters,
            cluster_mask: count - 1,
        }
    }

    fn clear(&self) {
        for cluster in &self.clusters {
            for entry in &cluster.entries {
                entry.clear();
            }
        }
    }

    fn hashfull(&self) -> u16 {
        let sample = self.clusters.len().min(250);
        if sample == 0 {
            return 0;
        }
        let mut used = 0;
        for index in 0..sample {
            for entry in &self.clusters[index].entries {
                if entry.load().is_some() {
                    used += 1;
                }
            }
        }
        (used * 1000 / (sample * TT_CLUSTER_SIZE)) as u16
    }

    #[inline(always)]
    fn probe(&self, key: u64) -> Option<TTEntry> {
        if key == 0 {
            return None;
        }
        let cluster = &self.clusters[self.cluster_index(key)];
        for entry in &cluster.entries {
            if let Some(found) = entry.load_for_key(key) {
                return Some(found);
            }
        }
        None
    }

    fn store(
        &self,
        key: u64,
        depth: i16,
        score: i32,
        eval: Option<i32>,
        best_move: Move,
        bound: Bound,
        age: u8,
    ) {
        let age = age & 0x3f;
        let cluster = &self.clusters[self.cluster_index(key)];
        let mut replacement_index = 0;
        let mut candidate = cluster.entries[0].load().unwrap_or_default();
        if candidate.key != key && candidate.key != 0 {
            for index in 1..TT_CLUSTER_SIZE {
                let entry = cluster.entries[index].load().unwrap_or_default();
                if entry.key == key || entry.key == 0 {
                    replacement_index = index;
                    candidate = entry;
                    break;
                }
                if (entry.age != age && candidate.age == age)
                    || (entry.age == candidate.age && entry.depth < candidate.depth)
                    || (entry.age != age && candidate.age != age && entry.depth < candidate.depth)
                {
                    replacement_index = index;
                    candidate = entry;
                }
            }
        }

        let exact_with_depth_margin = matches!(bound, Bound::Exact)
            && depth + TT_EXACT_REPLACE_DEPTH_MARGIN >= candidate.depth;
        if candidate.age != age
            || candidate.depth <= depth
            || exact_with_depth_margin
            || candidate.key != key
        {
            let move_to_store = if best_move.is_none() && candidate.key == key {
                candidate.best_move
            } else {
                best_move
            };
            let (eval_to_store, has_eval) = if let Some(eval) = eval {
                (eval, true)
            } else if candidate.key == key && candidate.has_eval {
                (candidate.eval, true)
            } else {
                (0, false)
            };
            cluster.entries[replacement_index].store(TTEntry {
                key,
                depth,
                score,
                eval: eval_to_store,
                best_move: move_to_store,
                bound,
                age,
                has_eval,
            });
        }
    }

    #[inline(always)]
    fn cluster_index(&self, key: u64) -> usize {
        key as usize & self.cluster_mask
    }
}

#[inline(always)]
fn pack_tt_entry(entry: TTEntry) -> u64 {
    let score = entry.score.clamp(-INF, INF) as i16 as u16 as u64;
    let eval = if entry.has_eval {
        entry.eval.clamp(i16::MIN as i32 + 1, i16::MAX as i32) as i16
    } else {
        TT_NO_EVAL
    } as u16 as u64;
    let mv = entry.best_move.raw() as u64;
    let depth = (entry.depth.clamp(i8::MIN as i16, i8::MAX as i16) as i8) as u8 as u64;
    let bound = match entry.bound {
        Bound::Upper => 0_u64,
        Bound::Lower => 1,
        Bound::Exact => 2,
    };
    let age = (entry.age & 0x3f) as u64;
    score | (eval << 16) | (mv << 32) | (depth << 48) | (bound << 56) | (age << 58)
}

#[inline(always)]
fn unpack_tt_entry(key: u64, data: u64) -> TTEntry {
    let score = i32::from(data as u16 as i16);
    let eval_i16 = ((data >> 16) as u16) as i16;
    let has_eval = eval_i16 != TT_NO_EVAL;
    let eval = if has_eval { i32::from(eval_i16) } else { 0 };
    let best_move = Move::from_raw((data >> 32) as u16);
    let depth = i16::from(((data >> 48) as u8) as i8);
    let bound = match (data >> 56) & 0b11 {
        1 => Bound::Lower,
        2 => Bound::Exact,
        _ => Bound::Upper,
    };
    let age = ((data >> 58) & 0x3f) as u8;
    TTEntry {
        key,
        depth,
        score,
        eval,
        best_move,
        bound,
        age,
        has_eval,
    }
}

#[derive(Debug, Clone)]
struct SearchHeuristics {
    history: Vec<i16>,
    countermoves: [[Move; BOARD_LEN]; BOARD_LEN],
    continuation_history: Vec<i16>,
    low_ply_history: Vec<i16>,
    pawn_history: Vec<i16>,
    capture_history: Vec<i16>,
    correction_history: Vec<i16>,
}

impl Default for SearchHeuristics {
    fn default() -> Self {
        Self {
            history: vec![0; 2 * BOARD_LEN * BOARD_LEN],
            countermoves: [[Move::NONE; BOARD_LEN]; BOARD_LEN],
            continuation_history: vec![0; 14 * BOARD_LEN * 14 * BOARD_LEN],
            low_ply_history: vec![0; LOW_PLY_HISTORY_SIZE * BOARD_LEN * BOARD_LEN],
            pawn_history: vec![0; PAWN_HISTORY_SIZE * 14 * BOARD_LEN],
            capture_history: vec![0; 14 * BOARD_LEN * 7],
            correction_history: vec![0; CORRECTION_HISTORY_SIZE * 2],
        }
    }
}

impl SearchHeuristics {
    fn empty() -> Self {
        Self {
            history: Vec::new(),
            countermoves: [[Move::NONE; BOARD_LEN]; BOARD_LEN],
            continuation_history: Vec::new(),
            low_ply_history: Vec::new(),
            pawn_history: Vec::new(),
            capture_history: Vec::new(),
            correction_history: Vec::new(),
        }
    }

    fn age(&mut self) {
        self.history.iter_mut().for_each(|entry| *entry /= 2);
        self.capture_history
            .iter_mut()
            .for_each(|entry| *entry /= 2);
        self.continuation_history
            .iter_mut()
            .for_each(|entry| *entry /= 2);
        self.low_ply_history
            .iter_mut()
            .for_each(|entry| *entry /= 2);
        self.pawn_history.iter_mut().for_each(|entry| *entry /= 2);
        self.correction_history
            .iter_mut()
            .for_each(|entry| *entry /= 2);
    }

    #[inline(always)]
    fn history_score(&self, color: Color, mv: Move) -> i32 {
        i32::from(self.history[history_index(color, mv)])
    }

    #[inline(always)]
    fn countermove(&self, prev_move: Move) -> Move {
        self.countermoves[prev_move.from().index()][prev_move.to().index()]
    }

    #[inline(always)]
    fn continuation_score(
        &self,
        prev_piece: Option<crate::board::Piece>,
        prev_to: Option<crate::board::Square>,
        current_piece: crate::board::Piece,
        mv: Move,
    ) -> i32 {
        let (Some(prev_piece), Some(prev_to)) = (prev_piece, prev_to) else {
            return 0;
        };
        i32::from(
            self.continuation_history[continuation_index(prev_piece, prev_to, current_piece, mv)],
        )
    }

    #[inline(always)]
    fn low_ply_score(&self, ply: u8, mv: Move) -> i32 {
        if ply as usize >= LOW_PLY_HISTORY_SIZE {
            return 0;
        }
        i32::from(self.low_ply_history[low_ply_index(ply, mv)])
    }

    #[inline(always)]
    fn pawn_history_score(&self, pawn_key: u64, piece: crate::board::Piece, mv: Move) -> i32 {
        i32::from(self.pawn_history[pawn_history_score_index(pawn_key, piece, mv)])
    }

    #[inline(always)]
    fn capture_history_score(
        &self,
        piece: crate::board::Piece,
        mv: Move,
        captured: PieceKind,
    ) -> i32 {
        i32::from(self.capture_history[capture_history_index(piece, mv, captured)])
    }

    #[inline(always)]
    fn correction_score(&self, key: u64, color: Color) -> i32 {
        i32::from(self.correction_history[correction_entry_index(key, color)])
    }

    fn record_quiet_cutoff(
        &mut self,
        color: Color,
        prev_move: Option<Move>,
        prev_piece: Option<crate::board::Piece>,
        prev_to: Option<crate::board::Square>,
        prev2_piece: Option<crate::board::Piece>,
        prev2_to: Option<crate::board::Square>,
        pawn_key: u64,
        ply: u8,
        best_piece: crate::board::Piece,
        best_move: Move,
        searched_quiets: &[(crate::board::Piece, Move)],
        bonus: i32,
    ) {
        update_history_entry(&mut self.history[history_index(color, best_move)], bonus);
        if let (Some(prev_piece), Some(prev_to)) = (prev_piece, prev_to) {
            update_history_entry(
                &mut self.continuation_history
                    [continuation_index(prev_piece, prev_to, best_piece, best_move)],
                bonus,
            );
        }
        if let (Some(prev2_piece), Some(prev2_to)) = (prev2_piece, prev2_to) {
            update_history_entry(
                &mut self.continuation_history
                    [continuation_index(prev2_piece, prev2_to, best_piece, best_move)],
                bonus / 2,
            );
        }
        if (ply as usize) < LOW_PLY_HISTORY_SIZE {
            update_history_entry(
                &mut self.low_ply_history[low_ply_index(ply, best_move)],
                bonus,
            );
        }
        update_history_entry(
            &mut self.pawn_history[pawn_history_score_index(pawn_key, best_piece, best_move)],
            bonus,
        );

        for (piece, mv) in searched_quiets {
            if *mv == best_move {
                continue;
            }
            update_history_entry(&mut self.history[history_index(color, *mv)], -bonus);
            if let (Some(prev_piece), Some(prev_to)) = (prev_piece, prev_to) {
                update_history_entry(
                    &mut self.continuation_history
                        [continuation_index(prev_piece, prev_to, *piece, *mv)],
                    -bonus,
                );
            }
            if let (Some(prev2_piece), Some(prev2_to)) = (prev2_piece, prev2_to) {
                update_history_entry(
                    &mut self.continuation_history
                        [continuation_index(prev2_piece, prev2_to, *piece, *mv)],
                    -bonus / 2,
                );
            }
            if (ply as usize) < LOW_PLY_HISTORY_SIZE {
                update_history_entry(&mut self.low_ply_history[low_ply_index(ply, *mv)], -bonus);
            }
            update_history_entry(
                &mut self.pawn_history[pawn_history_score_index(pawn_key, *piece, *mv)],
                -bonus,
            );
        }

        if let Some(prev_move) = prev_move {
            self.countermoves[prev_move.from().index()][prev_move.to().index()] = best_move;
        }
    }

    fn record_capture_cutoff(
        &mut self,
        piece: crate::board::Piece,
        best_move: Move,
        captured: PieceKind,
        searched_captures: &[(crate::board::Piece, Move, PieceKind)],
        bonus: i32,
    ) {
        update_history_entry(
            &mut self.capture_history[capture_history_index(piece, best_move, captured)],
            bonus,
        );
        for (prev_piece, prev_move, prev_captured) in searched_captures {
            if *prev_move == best_move {
                continue;
            }
            update_history_entry(
                &mut self.capture_history
                    [capture_history_index(*prev_piece, *prev_move, *prev_captured)],
                -bonus,
            );
        }
    }

    fn update_correction(&mut self, key: u64, color: Color, bonus: i32) {
        let bonus = bonus.clamp(-MAX_CORRECTION, MAX_CORRECTION);
        let entry = &mut self.correction_history[correction_entry_index(key, color)];
        let cur = i32::from(*entry);
        *entry = (cur + bonus - (cur * bonus.abs() / MAX_CORRECTION)) as i16;
    }
}

#[derive(Debug, Clone)]
struct RootLine {
    mv: Move,
    score: i32,
    pv: Vec<Move>,
}

#[derive(Default)]
struct WorkerSummary {
    lines: Vec<RootLine>,
    nodes: u64,
    qnodes: u64,
    tthits: u64,
    beta_cuts: u64,
    seldepth: u8,
}

#[derive(Debug, Clone, Copy)]
struct MoveOrderContext {
    side_to_move: Color,
    prev_piece: Option<Piece>,
    prev_to: Option<Square>,
    prev2_piece: Option<Piece>,
    prev2_to: Option<Square>,
    pawn_key: u64,
    killers: [Move; 2],
    countermove: Move,
    ply: u8,
}

#[derive(Debug, Clone, Copy)]
struct MoveEntry {
    mv: Move,
    piece: Piece,
    captured_kind: Option<PieceKind>,
    special_quiet: bool,
    see_score: i16,
    history_score: i32,
    order_score: i32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MovePickerStage {
    Captures,
    Quiets,
    BadCaptures,
    Done,
}

struct MainMovePicker {
    moves: SmallVec<[MoveEntry; 96]>,
    bad_captures: SmallVec<[MoveEntry; 16]>,
    tt_move: Move,
    stage: MovePickerStage,
    index: usize,
}

impl MainMovePicker {
    fn new(
        position: &mut Position,
        tt_move: Move,
        context: &SearchContext,
        order_context: &MoveOrderContext,
        in_check: bool,
    ) -> Self {
        let mut picker = Self {
            moves: SmallVec::new(),
            bad_captures: SmallVec::new(),
            tt_move: Move::NONE,
            stage: MovePickerStage::Captures,
            index: 0,
        };

        if in_check {
            let moves = position.generate_legal_moves_with_check(false, true);
            picker.push_entries(
                position,
                moves,
                tt_move,
                context,
                order_context,
                false,
                true,
            );
            picker.stage = MovePickerStage::Done;
            return picker;
        }

        if !tt_move.is_none() && position.is_legal_with_check(tt_move, false) {
            picker.tt_move = tt_move;
            picker.push_tt_move(position, tt_move, order_context);
        }
        picker
    }

    fn next(
        &mut self,
        position: &mut Position,
        context: &SearchContext,
        order_context: &MoveOrderContext,
    ) -> Option<MoveEntry> {
        while self.index >= self.moves.len() {
            self.moves.clear();
            self.index = 0;
            match self.stage {
                MovePickerStage::Captures => {
                    let mut captures = position.generate_legal_moves_with_check(true, false);
                    if !self.tt_move.is_none() {
                        captures.retain(|mv| *mv != self.tt_move);
                    }
                    self.push_entries(
                        position,
                        captures,
                        Move::NONE,
                        context,
                        order_context,
                        true,
                        false,
                    );
                    self.stage = MovePickerStage::Quiets;
                }
                MovePickerStage::Quiets => {
                    let mut quiets = position.generate_legal_quiets_with_check(false);
                    if !self.tt_move.is_none() {
                        quiets.retain(|mv| *mv != self.tt_move);
                    }
                    self.push_entries(
                        position,
                        quiets,
                        Move::NONE,
                        context,
                        order_context,
                        false,
                        false,
                    );
                    self.stage = MovePickerStage::BadCaptures;
                }
                MovePickerStage::BadCaptures => {
                    self.moves.extend(self.bad_captures.drain(..));
                    self.stage = MovePickerStage::Done;
                }
                MovePickerStage::Done => return None,
            }
        }
        // Lazy stable selection: preserves exact tie ordering of `sort_by_key`
        // while avoiding O(N log N) sorting on fail-high nodes.
        let mut best_idx = self.index;
        let mut best_score = self.moves[best_idx].order_score;
        for i in (self.index + 1)..self.moves.len() {
            let score = self.moves[i].order_score;
            if score > best_score {
                best_score = score;
                best_idx = i;
            }
        }
        if best_idx > self.index {
            self.moves[self.index..=best_idx].rotate_right(1);
        }
        let entry = self.moves[self.index];
        self.index += 1;
        Some(entry)
    }

    fn push_tt_move(&mut self, position: &Position, mv: Move, order_context: &MoveOrderContext) {
        let piece = position.piece_at(mv.from()).expect("tt move piece");
        let captured_kind = position.piece_at(mv.to()).map(|captured| captured.kind);
        self.moves.push(MoveEntry {
            mv,
            piece,
            captured_kind,
            special_quiet: captured_kind.is_none()
                && (mv == order_context.killers[0]
                    || mv == order_context.killers[1]
                    || mv == order_context.countermove),
            see_score: 0,
            history_score: 0,
            order_score: 100_000,
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn push_entries(
        &mut self,
        position: &Position,
        moves: MoveList,
        tt_move: Move,
        context: &SearchContext,
        order_context: &MoveOrderContext,
        defer_bad_captures: bool,
        in_check: bool,
    ) {
        if moves.is_empty() {
            return;
        }
        let mut cached_from: Option<(Square, bool)> = None;
        for mv in moves {
            let entry = main_move_entry(
                position,
                mv,
                tt_move,
                &context.heuristics,
                order_context,
                in_check,
                &mut cached_from,
            );
            if defer_bad_captures && entry.see_score < 0 {
                self.bad_captures.push(entry);
            } else {
                self.moves.push(entry);
            }
        }
    }
}

impl WorkerSummary {
    fn absorb(&mut self, other: WorkerSummary) {
        self.lines.extend(other.lines);
        self.nodes += other.nodes;
        self.qnodes += other.qnodes;
        self.tthits += other.tthits;
        self.beta_cuts += other.beta_cuts;
        self.seldepth = self.seldepth.max(other.seldepth);
    }

    fn from_context(mut context: SearchContext, lines: Vec<RootLine>) -> Self {
        context.flush_global_nodes();
        Self {
            lines,
            nodes: context.nodes,
            qnodes: context.qnodes,
            tthits: context.tthits,
            beta_cuts: context.beta_cuts,
            seldepth: context.seldepth,
        }
    }
}

struct SharedSearchControl {
    stopper: SearchStopper,
    internal_stop: AtomicBool,
    start: Instant,
    soft_limit: Option<Duration>,
    hard_limit: Option<Duration>,
    max_nodes: Option<u64>,
    global_nodes: AtomicU64,
}

impl SharedSearchControl {
    fn elapsed(&self) -> Duration {
        self.start.elapsed()
    }

    fn should_stop(&self) -> bool {
        self.stopper.is_stopped()
            || self.internal_stop.load(AtomicOrdering::Relaxed)
            || self
                .hard_limit
                .map(|limit| self.elapsed() >= limit)
                .unwrap_or(false)
            || self
                .max_nodes
                .map(|limit| self.global_nodes.load(AtomicOrdering::Relaxed) >= limit)
                .unwrap_or(false)
    }

    fn should_stop_with_pending_nodes(&self, pending_nodes: u64) -> bool {
        self.stopper.is_stopped()
            || self.internal_stop.load(AtomicOrdering::Relaxed)
            || self
                .hard_limit
                .map(|limit| self.elapsed() >= limit)
                .unwrap_or(false)
            || self
                .max_nodes
                .map(|limit| {
                    self.global_nodes
                        .load(AtomicOrdering::Relaxed)
                        .saturating_add(pending_nodes)
                        >= limit
                })
                .unwrap_or(false)
    }

    fn root_should_stop_after_iteration(
        &self,
        best_move_changed: bool,
        previous_score: i32,
        current_score: i32,
        depth: u8,
    ) -> bool {
        if self.stopper.is_stopped() {
            return true;
        }

        let Some(soft_limit) = self.soft_limit else {
            return false;
        };
        let elapsed = self.elapsed();
        if elapsed < soft_limit {
            return false;
        }

        let hard_limit = self.hard_limit;
        if !best_move_changed {
            let score_swing = (current_score - previous_score).abs();
            if depth >= 6 && score_swing <= 24 {
                return true;
            }
            if score_swing >= 80 {
                return hard_limit
                    .map(|limit| duration_reached_fraction(elapsed, limit, 9, 10))
                    .unwrap_or(false);
            }
            return hard_limit
                .map(|limit| duration_reached_fraction(elapsed, limit, 3, 4))
                .unwrap_or(false);
        }

        hard_limit
            .map(|limit| duration_reached_fraction(elapsed, limit, 3, 4))
            .unwrap_or(false)
    }

    fn should_dispatch_root_move(
        &self,
        completed: usize,
        min_complete: usize,
        depth: u8,
        candidate_score: i32,
        best_score: i32,
    ) -> bool {
        let Some(soft_limit) = self.soft_limit else {
            return true;
        };
        if completed < min_complete {
            return true;
        }

        let elapsed = self.elapsed();
        if elapsed >= soft_limit {
            return false;
        }
        if depth < 5 || candidate_score <= -INF / 2 {
            return true;
        }
        if elapsed.as_nanos().saturating_mul(4) < soft_limit.as_nanos().saturating_mul(3) {
            return true;
        }

        let margin = 60 + 12 * i32::from(depth);
        candidate_score + margin >= best_score
    }
}

struct SearchContext {
    searcher: Searcher,
    shared: Arc<SharedSearchControl>,
    heuristics: SearchHeuristics,
    write_back_heuristics: bool,
    stopped: bool,
    has_max_nodes: bool,
    nodes: u64,
    qnodes: u64,
    tthits: u64,
    beta_cuts: u64,
    seldepth: u8,
    killers: [[Move; 2]; MAX_KILLER_PLY],
    evals: [i32; MAX_KILLER_PLY],
    excluded_moves: [Move; MAX_KILLER_PLY],
    pending_global_nodes: u64,
    #[cfg(test)]
    singular_extensions: u64,
    #[cfg(test)]
    // Recursive quiet-check candidates, excluding terminal-only overflow checks.
    quiet_checks_searched: usize,
}

impl Drop for SearchContext {
    fn drop(&mut self) {
        if self.write_back_heuristics && !self.heuristics.history.is_empty() {
            *self.searcher.heuristics.lock() =
                std::mem::replace(&mut self.heuristics, SearchHeuristics::empty());
        }
    }
}

impl SearchContext {
    fn new(searcher: Searcher, shared: Arc<SharedSearchControl>) -> Self {
        let heuristics = {
            let mut guard = searcher.heuristics.lock();
            if guard.history.is_empty() {
                SearchHeuristics::default()
            } else {
                std::mem::replace(&mut *guard, SearchHeuristics::empty())
            }
        };
        Self::with_heuristics(searcher, shared, heuristics, true)
    }

    fn with_heuristics(
        searcher: Searcher,
        shared: Arc<SharedSearchControl>,
        heuristics: SearchHeuristics,
        write_back_heuristics: bool,
    ) -> Self {
        let has_max_nodes = shared.max_nodes.is_some();
        let stopped = shared.should_stop();
        Self {
            searcher,
            shared,
            heuristics,
            write_back_heuristics,
            stopped,
            has_max_nodes,
            nodes: 0,
            qnodes: 0,
            tthits: 0,
            beta_cuts: 0,
            seldepth: 0,
            killers: [[Move::NONE; 2]; MAX_KILLER_PLY],
            evals: [i32::MIN; MAX_KILLER_PLY],
            excluded_moves: [Move::NONE; MAX_KILLER_PLY],
            pending_global_nodes: 0,
            #[cfg(test)]
            singular_extensions: 0,
            #[cfg(test)]
            quiet_checks_searched: 0,
        }
    }

    #[inline(always)]
    fn should_stop(&self) -> bool {
        self.stopped
    }

    #[inline(always)]
    fn visit_node(&mut self, ply: u8) {
        self.nodes += 1;
        self.seldepth = self.seldepth.max(ply);
        self.pending_global_nodes += 1;
        if self.pending_global_nodes >= NODE_FLUSH_INTERVAL || self.has_max_nodes {
            self.flush_and_check_stop();
        }
    }

    #[inline(always)]
    fn visit_qnode(&mut self, ply: u8) {
        self.nodes += 1;
        self.qnodes += 1;
        self.seldepth = self.seldepth.max(ply);
        self.pending_global_nodes += 1;
        if self.pending_global_nodes >= NODE_FLUSH_INTERVAL || self.has_max_nodes {
            self.flush_and_check_stop();
        }
    }

    fn flush_and_check_stop(&mut self) {
        if self.pending_global_nodes >= NODE_FLUSH_INTERVAL {
            self.flush_global_nodes();
            if !self.stopped && self.shared.should_stop() {
                self.stopped = true;
            }
        } else if self.has_max_nodes
            && !self.stopped
            && self
                .shared
                .should_stop_with_pending_nodes(self.pending_global_nodes)
        {
            self.stopped = true;
        }
    }

    #[inline(always)]
    fn corrected_static_eval(&self, position: &Position, raw: i32) -> i32 {
        raw + self
            .heuristics
            .correction_score(position.pawn_hash(), position.side_to_move())
            / 16
    }

    fn killer_pair(&self, ply: u8) -> [Move; 2] {
        self.killers
            .get(ply as usize)
            .copied()
            .unwrap_or([Move::NONE; 2])
    }

    fn store_killer(&mut self, ply: u8, mv: Move) {
        if let Some(killers) = self.killers.get_mut(ply as usize) {
            if killers[0] == mv {
                return;
            }
            killers[1] = killers[0];
            killers[0] = mv;
        }
    }

    fn record_eval(&mut self, ply: u8, eval: i32) {
        if let Some(slot) = self.evals.get_mut(ply as usize) {
            *slot = eval;
        }
    }

    fn improving(&self, ply: u8, eval: i32) -> bool {
        let ply = ply as usize;
        if ply >= 2 {
            let prev = self.evals[ply - 2];
            if prev != i32::MIN {
                return eval >= prev;
            }
        }
        if ply >= 4 {
            let prev = self.evals[ply - 4];
            if prev != i32::MIN {
                return eval >= prev;
            }
        }
        false
    }

    fn flush_global_nodes(&mut self) {
        if self.pending_global_nodes == 0 {
            return;
        }
        self.shared
            .global_nodes
            .fetch_add(self.pending_global_nodes, AtomicOrdering::Relaxed);
        self.pending_global_nodes = 0;
    }
}

#[derive(Debug, Clone)]
pub struct Searcher {
    options: Options,
    nnue: Option<Arc<NnueNetwork>>,
    nnue_status: NnueStatus,
    tt: Arc<SharedTranspositionTable>,
    tt_age: Arc<AtomicU8>,
    heuristics: Arc<Mutex<SearchHeuristics>>,
}

impl Searcher {
    pub fn new() -> Result<Self, NnueError> {
        let options = Options::default();
        let tt = Arc::new(SharedTranspositionTable::new(options.hash_mb));
        let nnue = Arc::new(NnueNetwork::default_network()?);
        let nnue_status = NnueStatus {
            loaded: true,
            configured_file: String::new(),
            loaded_file: nnue.loaded_file().to_string(),
            default_file: DEFAULT_NNUE_FILE_NAME.to_string(),
            description: nnue.description().to_string(),
            error: None,
        };
        Ok(Self {
            options,
            nnue: Some(nnue),
            nnue_status,
            tt,
            tt_age: Arc::new(AtomicU8::new(0)),
            heuristics: Arc::new(Mutex::new(SearchHeuristics::default())),
        })
    }

    pub fn without_default_network() -> Self {
        let options = Options::default();
        Self {
            tt: Arc::new(SharedTranspositionTable::new(options.hash_mb)),
            tt_age: Arc::new(AtomicU8::new(0)),
            heuristics: Arc::new(Mutex::new(SearchHeuristics::default())),
            options,
            nnue: None,
            nnue_status: NnueStatus {
                loaded: false,
                configured_file: String::new(),
                loaded_file: String::new(),
                default_file: DEFAULT_NNUE_FILE_NAME.to_string(),
                description: String::new(),
                error: None,
            },
        }
    }

    pub fn options(&self) -> &Options {
        &self.options
    }

    pub fn nnue_status(&self) -> NnueStatus {
        self.nnue_status.clone()
    }

    pub fn clear_hash(&mut self) {
        self.tt.clear();
        self.tt_age.store(0, AtomicOrdering::Relaxed);
    }

    pub fn set_option(&mut self, name: &str, value: &str) -> Result<(), String> {
        let normalized = normalize_option_name(name);
        match normalized.as_str() {
            "hash" => {
                let hash_mb = value
                    .trim()
                    .parse::<usize>()
                    .map_err(|err| err.to_string())?;
                self.options.hash_mb = hash_mb.clamp(1, 4096);
                self.tt = Arc::new(SharedTranspositionTable::new(self.options.hash_mb));
                self.tt_age.store(0, AtomicOrdering::Relaxed);
            }
            "threads" => {
                let threads = value
                    .trim()
                    .parse::<usize>()
                    .map_err(|err| err.to_string())?;
                self.options.threads = threads.clamp(1, 64);
            }
            "multipv" => {
                let multi_pv = value
                    .trim()
                    .parse::<usize>()
                    .map_err(|err| err.to_string())?;
                self.options.multi_pv = multi_pv.clamp(1, 16);
            }
            "move overhead" => {
                let ms = value.trim().parse::<u64>().map_err(|err| err.to_string())?;
                self.options.move_overhead = Duration::from_millis(ms.min(5_000));
            }
            "clear hash" => self.clear_hash(),
            "eval file" | "evalfile" => {
                let file = value.trim();
                if file.is_empty() || file == "<empty>" {
                    let network =
                        Arc::new(NnueNetwork::default_network().map_err(|err| err.to_string())?);
                    self.nnue = Some(network.clone());
                    self.options.eval_file.clear();
                    self.nnue_status = NnueStatus {
                        loaded: true,
                        configured_file: String::new(),
                        loaded_file: network.loaded_file().to_string(),
                        default_file: DEFAULT_NNUE_FILE_NAME.to_string(),
                        description: network.description().to_string(),
                        error: None,
                    };
                } else {
                    let network =
                        Arc::new(NnueNetwork::from_file(file).map_err(|err| err.to_string())?);
                    self.nnue = Some(network.clone());
                    self.options.eval_file = file.to_string();
                    self.nnue_status = NnueStatus {
                        loaded: true,
                        configured_file: self.options.eval_file.clone(),
                        loaded_file: network.loaded_file().to_string(),
                        default_file: DEFAULT_NNUE_FILE_NAME.to_string(),
                        description: network.description().to_string(),
                        error: None,
                    };
                }
            }
            _ => return Err(format!("unknown option {name:?}")),
        }
        Ok(())
    }

    pub fn load_nnue_from_bytes(
        &mut self,
        name: impl Into<String>,
        loaded_file: impl Into<String>,
        data: &[u8],
    ) -> Result<(), NnueError> {
        let network = Arc::new(NnueNetwork::from_bytes(name, loaded_file, data)?);
        self.nnue_status = NnueStatus {
            loaded: true,
            configured_file: self.options.eval_file.clone(),
            loaded_file: network.loaded_file().to_string(),
            default_file: DEFAULT_NNUE_FILE_NAME.to_string(),
            description: network.description().to_string(),
            error: None,
        };
        self.nnue = Some(network);
        Ok(())
    }

    pub fn evaluate(&self, position: &mut Position) -> EvalDetails {
        match self.evaluate_score(position) {
            Ok(score) => EvalDetails {
                side_to_move: position.side_to_move(),
                white_perspective: if position.side_to_move() == Color::White {
                    score
                } else {
                    -score
                },
                final_score: score,
                error: None,
            },
            Err(err) => EvalDetails {
                side_to_move: position.side_to_move(),
                white_perspective: 0,
                final_score: 0,
                error: Some(err.to_string()),
            },
        }
    }

    pub fn evaluate_trace(
        &self,
        position: &mut Position,
    ) -> Result<(EvalDetails, NnueTrace), NnueError> {
        let nnue = self
            .nnue
            .as_ref()
            .ok_or_else(|| NnueError::Io("no nnue network is loaded".to_string()))?;
        let (_, mut trace) = nnue.evaluate(position)?;
        let score = nnue_adjusted_score(position, trace.psqt, trace.positional);
        trace.final_score = score;
        trace.white_perspective = if position.side_to_move() == Color::White {
            score
        } else {
            -score
        };
        Ok((
            EvalDetails {
                side_to_move: position.side_to_move(),
                white_perspective: if position.side_to_move() == Color::White {
                    score
                } else {
                    -score
                },
                final_score: score,
                error: None,
            },
            trace,
        ))
    }

    pub fn search(
        &self,
        position: &Position,
        limits: SearchLimits,
        stopper: Option<SearchStopper>,
    ) -> SearchReport {
        let start = Instant::now();
        self.age_heuristics();
        let tt_age = self
            .tt_age
            .fetch_add(1, AtomicOrdering::Relaxed)
            .wrapping_add(1);
        let budget = compute_search_budget(position.side_to_move(), &self.options, &limits);
        let shared = Arc::new(SharedSearchControl {
            stopper: stopper.unwrap_or_default(),
            internal_stop: AtomicBool::new(false),
            start,
            soft_limit: budget.soft_limit,
            hard_limit: budget.hard_limit,
            max_nodes: limits.nodes,
            global_nodes: AtomicU64::new(0),
        });

        let mut root = position.clone();
        if let Some(network) = &self.nnue {
            network.prepare_position(&mut root);
        }
        let mut root_lines = root
            .generate_legal_moves_mut(false)
            .into_iter()
            .filter(|mv| !limits.ban_moves.contains(mv))
            .map(|mv| RootLine {
                mv,
                score: -INF,
                pv: vec![mv],
            })
            .collect::<Vec<_>>();

        if root_lines.is_empty() {
            let score = match position.game_result() {
                RepetitionResult::Win => MATE,
                RepetitionResult::Lose => -MATE,
                RepetitionResult::Draw | RepetitionResult::None => 0,
            };
            return SearchReport {
                best_move: Move::NONE,
                ponder_move: Move::NONE,
                score,
                depth: 0,
                seldepth: 0,
                nodes: 0,
                nps: 0,
                hashfull: self.tt_hashfull(),
                tthits: 0,
                qnodes: 0,
                beta_cuts: 0,
                time: start.elapsed(),
                pv: Vec::new(),
                pv_index: 1,
            };
        }

        let target_depth = limits
            .depth
            .unwrap_or(MAX_SEARCH_DEPTH)
            .clamp(1, MAX_SEARCH_DEPTH);
        let mut best = SearchReport {
            best_move: root_lines[0].mv,
            ponder_move: Move::NONE,
            score: 0,
            depth: 0,
            seldepth: 0,
            nodes: 0,
            nps: 0,
            hashfull: 0,
            tthits: 0,
            qnodes: 0,
            beta_cuts: 0,
            time: Duration::ZERO,
            pv: root_lines[0].pv.clone(),
            pv_index: 1,
        };
        let mut prev_score = 0;
        let mut prev_best_move = Move::NONE;
        let mut last_completed_score = 0;
        let use_direct_root = self.options.multi_pv == 1 && limits.ban_moves.is_empty();
        if use_direct_root {
            let helper_count = if limits.ponder {
                0
            } else {
                self.options.threads.saturating_sub(1)
            };
            thread::scope(|scope| {
                let mut helpers = Vec::with_capacity(helper_count);
                for worker_id in 0..helper_count {
                    let searcher = self.clone();
                    let shared_helper = Arc::clone(&shared);
                    let mut worker_root = root.clone();
                    helpers.push(scope.spawn(move || {
                        let mut context = SearchContext::with_heuristics(
                            searcher,
                            shared_helper,
                            SearchHeuristics::default(),
                            false,
                        );
                        let mut pv = PvLine::new();
                        let mut helper_depth = 1_u8;
                        while helper_depth <= target_depth && !context.should_stop() {
                            let search_d = helper_depth
                                .saturating_add(((worker_id + helper_depth as usize) & 1) as u8)
                                .min(target_depth);
                            pv.clear();
                            let _ = negamax(
                                &mut worker_root,
                                &mut context,
                                i32::from(search_d),
                                -INF,
                                INF,
                                0,
                                None,
                                true,
                                &mut pv,
                            );
                            helper_depth = helper_depth.saturating_add(1);
                        }
                        context.flush_global_nodes();
                    }));
                }

                let mut main_context = SearchContext::new(self.clone(), Arc::clone(&shared));
                for depth in 1..=target_depth {
                    if main_context.should_stop() || shared.should_stop() {
                        break;
                    }

                    let mut pv = PvLine::new();
                    let score = if depth > 1 {
                        let mut window = 12 + 18 * i32::from(depth) / 4;
                        let mut alpha = (prev_score - window).max(-INF);
                        let mut beta = (prev_score + window).min(INF);
                        loop {
                            pv.clear();
                            let s = negamax(
                                &mut root,
                                &mut main_context,
                                i32::from(depth),
                                alpha,
                                beta,
                                0,
                                None,
                                true,
                                &mut pv,
                            );
                            if main_context.should_stop() || pv.is_empty() {
                                break s;
                            }
                            if s <= alpha {
                                beta = (alpha + beta) / 2;
                                window += window / 2;
                                alpha = if window > 512 {
                                    -INF
                                } else {
                                    (s - window).max(-INF)
                                };
                                continue;
                            }
                            if s >= beta {
                                window += window / 2;
                                beta = if window > 512 {
                                    INF
                                } else {
                                    (s + window).min(INF)
                                };
                                continue;
                            }
                            prev_score = s;
                            break s;
                        }
                    } else {
                        let s = negamax(
                            &mut root,
                            &mut main_context,
                            i32::from(depth),
                            -INF,
                            INF,
                            0,
                            None,
                            true,
                            &mut pv,
                        );
                        if !pv.is_empty() {
                            prev_score = s;
                        }
                        s
                    };

                    main_context.flush_global_nodes();
                    if (main_context.should_stop() || shared.should_stop()) && depth > 1 {
                        break;
                    }
                    let Some(&best_mv) = pv.first() else {
                        break;
                    };

                    let elapsed = shared.elapsed();
                    let nodes = shared.global_nodes.load(AtomicOrdering::Relaxed);
                    let nps = if elapsed.is_zero() {
                        nodes
                    } else {
                        ((nodes as f64 / elapsed.as_secs_f64()) as u64).max(1)
                    };
                    let report = SearchReport {
                        best_move: best_mv,
                        ponder_move: pv.get(1).copied().unwrap_or(Move::NONE),
                        score,
                        depth,
                        seldepth: main_context.seldepth.max(depth),
                        nodes,
                        nps,
                        hashfull: self.tt_hashfull(),
                        tthits: main_context.tthits,
                        qnodes: main_context.qnodes,
                        beta_cuts: main_context.beta_cuts,
                        time: elapsed,
                        pv: pv.to_vec(),
                        pv_index: 1,
                    };
                    if let Some(reporter) = &limits.reporter {
                        reporter(report.clone());
                    }
                    best = report;

                    let best_move_changed = best.best_move != prev_best_move;
                    prev_best_move = best.best_move;
                    if shared.root_should_stop_after_iteration(
                        best_move_changed,
                        last_completed_score,
                        best.score,
                        depth,
                    ) {
                        break;
                    }
                    last_completed_score = best.score;
                }
                main_context.flush_global_nodes();
                shared.internal_stop.store(true, AtomicOrdering::Relaxed);
                for handle in helpers {
                    let _ = handle.join();
                }
            });

            best.time = shared.elapsed();
            best.nodes = shared.global_nodes.load(AtomicOrdering::Relaxed);
            best.hashfull = self.tt_hashfull();
            best.nps = if best.time.is_zero() {
                best.nodes
            } else {
                ((best.nodes as f64 / best.time.as_secs_f64()) as u64).max(1)
            };
            return best;
        }

        for depth in 1..=target_depth {
            if shared.should_stop() {
                break;
            }

            sort_root_lines(&mut root_lines);
            let use_parallel = self.options.threads > 1 && root_lines.len() > 1 && !limits.ponder;
            let min_complete = if use_parallel {
                let mut target = 4usize.max(self.options.threads * 2);
                if self.options.multi_pv > 1 {
                    target = target.max(self.options.multi_pv.min(root_lines.len()));
                }
                target.min(root_lines.len())
            } else {
                root_lines.len()
            };

            let mut summary;
            if depth > 1 {
                let mut window = 12 + 18 * i32::from(depth) / 4;
                loop {
                    let alpha = (prev_score - window).max(-INF);
                    let beta = (prev_score + window).min(INF);
                    summary = if use_parallel {
                        self.search_root_parallel(
                            &root,
                            &root_lines,
                            depth,
                            alpha,
                            beta,
                            min_complete,
                            tt_age,
                            Arc::clone(&shared),
                        )
                    } else {
                        self.search_root_serial(
                            &root,
                            &root_lines,
                            depth,
                            alpha,
                            beta,
                            tt_age,
                            Arc::clone(&shared),
                        )
                    };

                    if shared.should_stop() && depth > 1 {
                        break;
                    }
                    if summary.lines.is_empty() {
                        break;
                    }

                    sort_root_lines(&mut summary.lines);
                    let best_score = summary.lines[0].score;
                    if best_score <= alpha {
                        window += window / 2;
                        if window > 512 {
                            summary = if use_parallel {
                                self.search_root_parallel(
                                    &root,
                                    &root_lines,
                                    depth,
                                    -INF,
                                    INF,
                                    min_complete,
                                    tt_age,
                                    Arc::clone(&shared),
                                )
                            } else {
                                self.search_root_serial(
                                    &root,
                                    &root_lines,
                                    depth,
                                    -INF,
                                    INF,
                                    tt_age,
                                    Arc::clone(&shared),
                                )
                            };
                            break;
                        }
                        continue;
                    }
                    if best_score >= beta {
                        window += window / 2;
                        if window > 512 {
                            summary = if use_parallel {
                                self.search_root_parallel(
                                    &root,
                                    &root_lines,
                                    depth,
                                    -INF,
                                    INF,
                                    min_complete,
                                    tt_age,
                                    Arc::clone(&shared),
                                )
                            } else {
                                self.search_root_serial(
                                    &root,
                                    &root_lines,
                                    depth,
                                    -INF,
                                    INF,
                                    tt_age,
                                    Arc::clone(&shared),
                                )
                            };
                            break;
                        }
                        continue;
                    }
                    prev_score = best_score;
                    break;
                }
            } else {
                summary = if use_parallel {
                    self.search_root_parallel(
                        &root,
                        &root_lines,
                        depth,
                        -INF,
                        INF,
                        min_complete,
                        tt_age,
                        Arc::clone(&shared),
                    )
                } else {
                    self.search_root_serial(
                        &root,
                        &root_lines,
                        depth,
                        -INF,
                        INF,
                        tt_age,
                        Arc::clone(&shared),
                    )
                };
                if !summary.lines.is_empty() {
                    sort_root_lines(&mut summary.lines);
                    prev_score = summary.lines[0].score;
                }
            };

            if shared.should_stop() && depth > 1 {
                break;
            }
            if summary.lines.is_empty() {
                break;
            }

            sort_root_lines(&mut summary.lines);
            let root_search_complete = summary.lines.len() >= root_lines.len();
            if root_search_complete {
                root_lines = summary.lines.clone();
            } else {
                merge_root_lines(&mut root_lines, &summary.lines);
            }

            let elapsed = shared.elapsed();
            let nodes = shared.global_nodes.load(AtomicOrdering::Relaxed);
            let nps = if elapsed.is_zero() {
                nodes
            } else {
                ((nodes as f64 / elapsed.as_secs_f64()) as u64).max(1)
            };
            let report_lines = if root_search_complete {
                &root_lines
            } else {
                &summary.lines
            };
            let multi_pv = self.options.multi_pv.min(report_lines.len());
            for (index, line) in report_lines.iter().take(multi_pv).enumerate() {
                let report = SearchReport {
                    best_move: line.mv,
                    ponder_move: line.pv.get(1).copied().unwrap_or(Move::NONE),
                    score: line.score,
                    depth,
                    seldepth: summary.seldepth.max(depth),
                    nodes,
                    nps,
                    hashfull: self.tt_hashfull(),
                    tthits: summary.tthits,
                    qnodes: summary.qnodes,
                    beta_cuts: summary.beta_cuts,
                    time: elapsed,
                    pv: line.pv.clone(),
                    pv_index: index + 1,
                };
                if let Some(reporter) = &limits.reporter {
                    reporter(report.clone());
                }
                if index == 0 {
                    best = report;
                }
            }

            let best_move_changed = best.best_move != prev_best_move;
            prev_best_move = best.best_move;
            if shared.root_should_stop_after_iteration(
                best_move_changed,
                last_completed_score,
                best.score,
                depth,
            ) {
                break;
            }
            last_completed_score = best.score;
        }

        best.time = shared.elapsed();
        best.nodes = shared.global_nodes.load(AtomicOrdering::Relaxed);
        best.hashfull = self.tt_hashfull();
        best.nps = if best.time.is_zero() {
            best.nodes
        } else {
            ((best.nodes as f64 / best.time.as_secs_f64()) as u64).max(1)
        };
        best
    }

    fn evaluate_score(&self, position: &mut Position) -> Result<i32, NnueError> {
        match &self.nnue {
            Some(nnue) => {
                let evaluation = nnue.evaluate_value(position)?;
                Ok(nnue_adjusted_score(
                    position,
                    evaluation.psqt,
                    evaluation.positional,
                ))
            }
            None => Err(NnueError::Io("no nnue network is loaded".to_string())),
        }
    }

    fn tt_hashfull(&self) -> u16 {
        self.tt.hashfull()
    }

    fn tt_probe(&self, key: u64) -> Option<TTEntry> {
        self.tt.probe(key)
    }

    fn tt_store(
        &self,
        key: u64,
        depth: i16,
        score: i32,
        eval: Option<i32>,
        best_move: Move,
        bound: Bound,
        age: u8,
    ) {
        self.tt
            .store(key, depth, score, eval, best_move, bound, age);
    }

    fn age_heuristics(&self) {
        self.heuristics.lock().age();
    }

    fn search_root_serial(
        &self,
        position: &Position,
        root_lines: &[RootLine],
        depth: u8,
        mut alpha: i32,
        beta: i32,
        _tt_age: u8,
        shared: Arc<SharedSearchControl>,
    ) -> WorkerSummary {
        let mut context = SearchContext::new(self.clone(), shared);
        let mut root = position.clone();
        if let Some(network) = &self.nnue {
            network.prepare_position(&mut root);
        }
        let mut lines = Vec::with_capacity(root_lines.len());
        for (index, root_line) in root_lines.iter().enumerate() {
            if context.should_stop() {
                break;
            }
            let mv = root_line.mv;
            root.do_move_unchecked(mv).expect("root move must be legal");
            let mut child_pv = PvLine::new();
            let score = if index == 0 {
                -negamax(
                    &mut root,
                    &mut context,
                    depth as i32 - 1,
                    -beta,
                    -alpha,
                    1,
                    Some(mv),
                    true,
                    &mut child_pv,
                )
            } else {
                let mut score = -negamax(
                    &mut root,
                    &mut context,
                    depth as i32 - 1,
                    -alpha - 1,
                    -alpha,
                    1,
                    Some(mv),
                    true,
                    &mut child_pv,
                );
                if score > alpha {
                    child_pv.clear();
                    score = -negamax(
                        &mut root,
                        &mut context,
                        depth as i32 - 1,
                        -beta,
                        -alpha,
                        1,
                        Some(mv),
                        true,
                        &mut child_pv,
                    );
                }
                score
            };
            root.undo_move();
            if context.should_stop() {
                break;
            }
            alpha = alpha.max(score);
            let mut pv = vec![mv];
            pv.extend(child_pv);
            lines.push(RootLine { mv, score, pv });
            if score >= beta {
                break;
            }
        }
        WorkerSummary::from_context(context, lines)
    }

    fn search_root_parallel(
        &self,
        position: &Position,
        root_lines: &[RootLine],
        depth: u8,
        alpha: i32,
        beta: i32,
        min_complete: usize,
        _tt_age: u8,
        shared: Arc<SharedSearchControl>,
    ) -> WorkerSummary {
        let worker_count = self.options.threads.min(root_lines.len()).max(1);
        let next_index = Arc::new(AtomicUsize::new(0));
        let completed = Arc::new(AtomicUsize::new(0));
        let shared_alpha = Arc::new(AtomicI32::new(alpha));
        let fail_high = Arc::new(AtomicBool::new(false));
        let base_heuristics = self.heuristics.lock().clone();
        thread::scope(|scope| {
            let mut handles = Vec::with_capacity(worker_count);
            for worker_id in 0..worker_count {
                let searcher = self.clone();
                let shared = Arc::clone(&shared);
                let next_index = Arc::clone(&next_index);
                let completed = Arc::clone(&completed);
                let shared_alpha = Arc::clone(&shared_alpha);
                let fail_high = Arc::clone(&fail_high);
                let worker_heuristics = base_heuristics.clone();
                handles.push(scope.spawn(move || {
                    let mut context = SearchContext::with_heuristics(
                        searcher,
                        shared,
                        worker_heuristics,
                        worker_id == 0,
                    );
                    let mut root = position.clone();
                    if let Some(network) = &context.searcher.nnue {
                        network.prepare_position(&mut root);
                    }
                    let mut lines = Vec::new();
                    loop {
                        if context.should_stop() || fail_high.load(AtomicOrdering::Relaxed) {
                            break;
                        }
                        let index = next_index.fetch_add(1, AtomicOrdering::Relaxed);
                        if index >= root_lines.len() {
                            break;
                        }
                        let root_line = &root_lines[index];
                        let completed_count = completed.load(AtomicOrdering::Relaxed);
                        let best_score = shared_alpha.load(AtomicOrdering::Relaxed);
                        if !context.shared.should_dispatch_root_move(
                            completed_count,
                            min_complete,
                            depth,
                            root_line.score,
                            best_score,
                        ) {
                            break;
                        }
                        let mv = root_line.mv;
                        root.do_move_unchecked(mv).expect("root move must be legal");
                        let mut child_pv = PvLine::new();
                        let current_alpha = shared_alpha.load(AtomicOrdering::Relaxed);
                        let score = if index == 0 {
                            -negamax(
                                &mut root,
                                &mut context,
                                depth as i32 - 1,
                                -beta,
                                -current_alpha,
                                1,
                                Some(mv),
                                true,
                                &mut child_pv,
                            )
                        } else {
                            let mut score = -negamax(
                                &mut root,
                                &mut context,
                                depth as i32 - 1,
                                -current_alpha - 1,
                                -current_alpha,
                                1,
                                Some(mv),
                                true,
                                &mut child_pv,
                            );
                            if score > current_alpha && score < beta {
                                child_pv.clear();
                                score = -negamax(
                                    &mut root,
                                    &mut context,
                                    depth as i32 - 1,
                                    -beta,
                                    -current_alpha,
                                    1,
                                    Some(mv),
                                    true,
                                    &mut child_pv,
                                );
                            }
                            score
                        };
                        root.undo_move();
                        if context.should_stop() {
                            break;
                        }
                        let _ = shared_alpha.fetch_max(score, AtomicOrdering::Relaxed);
                        if score >= beta {
                            fail_high.store(true, AtomicOrdering::Relaxed);
                        }
                        completed.fetch_add(1, AtomicOrdering::Relaxed);
                        let mut pv = vec![mv];
                        pv.extend(child_pv);
                        lines.push(RootLine { mv, score, pv });
                    }
                    WorkerSummary::from_context(context, lines)
                }));
            }

            let mut summary = WorkerSummary::default();
            for handle in handles {
                summary.absorb(handle.join().expect("root worker panicked"));
            }
            summary
        })
    }

    #[cfg(test)]
    fn static_eval_pair(&self, position: &mut Position) -> (i32, i32) {
        let raw = self
            .evaluate_score(position)
            .unwrap_or_else(|_| material_eval(position));
        let guard = self.heuristics.lock();
        let correction = if guard.correction_history.is_empty() {
            0
        } else {
            guard.correction_score(position.pawn_hash(), position.side_to_move()) / 16
        };
        (raw, raw + correction)
    }
}

fn negamax(
    position: &mut Position,
    context: &mut SearchContext,
    mut depth: i32,
    mut alpha: i32,
    beta: i32,
    ply: u8,
    prev_move: Option<Move>,
    allow_null_move: bool,
    pv: &mut PvLine,
) -> i32 {
    context.visit_node(ply);
    if context.should_stop() {
        return 0;
    }

    if let Some(result) = position.repetition_outcome(ply as usize) {
        match result {
            RepetitionResult::Win => return MATE - ply as i32,
            RepetitionResult::Lose => return -MATE + ply as i32,
            RepetitionResult::Draw => return 0,
            RepetitionResult::None => {}
        }
    }
    if position.is_draw() {
        return 0;
    }

    // Xiangqi stalemate is a loss, even when static evaluation or a cached
    // bound would otherwise cut off before move generation.
    let in_check = position.side_in_check();
    if !position.has_legal_moves_with_check(in_check) {
        pv.clear();
        return -MATE + i32::from(ply);
    }

    let original_alpha = alpha;
    let root_node = ply == 0;
    let pv_node = alpha != beta - 1;
    let side_to_move = position.side_to_move();
    let key = position.key();
    let tt_age = context.searcher.tt_age.load(AtomicOrdering::Relaxed);
    if ply >= MAX_SEARCH_DEPTH {
        pv.clear();
        return if in_check {
            0
        } else {
            static_eval_pair_for_node(position, context, None).1
        };
    }
    let excluded_move = context.excluded_moves[ply as usize];
    let in_singular = !excluded_move.is_none();
    if in_check {
        depth += 1;
    }
    let (tt_move, tt_score, tt_bound, tt_depth, tt_eval) = if in_singular {
        (Move::NONE, 0, Bound::Upper, 0, None)
    } else if let Some(entry) = context.searcher.tt_probe(key) {
        context.tthits += 1;
        let tt_score = tt_score_to_value(entry.score, ply);
        if !pv_node {
            if entry.depth >= depth as i16 {
                match entry.bound {
                    Bound::Exact => return tt_score,
                    Bound::Lower if tt_score >= beta => return tt_score,
                    Bound::Upper if tt_score <= alpha => return tt_score,
                    _ => {}
                }
            } else if !root_node
                && depth >= 5
                && beta.abs() < MATE_SCORE
                && matches!(entry.bound, Bound::Lower)
                && entry.depth + 2 >= depth as i16
                && tt_score >= beta + 90
            {
                return tt_score;
            }
        }
        (
            entry.best_move,
            tt_score,
            entry.bound,
            entry.depth,
            entry.has_eval.then_some(entry.eval),
        )
    } else {
        (Move::NONE, 0, Bound::Upper, 0, None)
    };

    if depth <= 0 {
        return qsearch(
            position,
            context,
            alpha,
            beta,
            ply,
            QSEARCH_CHECK_BUDGET,
            pv,
            true,
        );
    }

    alpha = alpha.max(-MATE);
    let beta = beta.min(MATE - 1);
    if alpha >= beta {
        return alpha;
    }

    let mut static_eval_raw = None;
    let mut static_eval = None;
    let mut improving = false;
    let mut futility_pruning = false;
    if !root_node && !in_check && !in_singular {
        let (raw_eval, corrected_eval) = static_eval_pair_for_node(position, context, tt_eval);
        static_eval_raw = Some(raw_eval);
        static_eval = Some(corrected_eval);
        context.record_eval(ply, corrected_eval);
        improving = context.improving(ply, corrected_eval);

        if !pv_node {
            if depth <= 3 {
                let razoring_margin = 300 + 200 * depth;
                if corrected_eval + razoring_margin < alpha {
                    let q_score = qsearch(position, context, alpha, beta, ply, 0, pv, true);
                    if depth == 1 || q_score < alpha {
                        return q_score;
                    }
                }
            }

            let mut rfp_margin = 90 * depth;
            if improving {
                rfp_margin -= 35;
            }
            if depth <= 5 && beta.abs() < MATE_SCORE && corrected_eval - rfp_margin >= beta {
                return corrected_eval - rfp_margin;
            }

            if depth <= 3 && alpha.abs() < MATE_SCORE {
                let mut futility_margin = 180 * depth;
                if improving {
                    futility_margin += 40;
                }
                if corrected_eval + futility_margin <= alpha {
                    futility_pruning = true;
                }
            }
        }
    }

    if !root_node
        && !pv_node
        && !in_singular
        && allow_null_move
        && !in_check
        && ply > 0
        && depth > 2
        && beta.abs() < MATE_SCORE
        && null_move_material_ok(position)
    {
        let (raw_eval, corrected_eval) =
            if let (Some(raw_eval), Some(corrected_eval)) = (static_eval_raw, static_eval) {
                (raw_eval, corrected_eval)
            } else {
                static_eval_pair_for_node(position, context, tt_eval)
            };
        static_eval_raw = Some(raw_eval);
        static_eval = Some(corrected_eval);
        if corrected_eval >= beta {
            let reduction =
                (3 + depth / 5 + ((corrected_eval - beta) / 250).clamp(0, 2)).min(depth - 1);
            let mut null_pv = PvLine::new();
            position.do_null_move();
            let score = -negamax(
                position,
                context,
                depth - 1 - reduction,
                -beta,
                -beta + 1,
                ply + 1,
                None,
                false,
                &mut null_pv,
            );
            position.undo_null_move();
            if context.should_stop() {
                return 0;
            }
            if score >= beta {
                let null_score = if score >= MATE_SCORE { beta } else { score };
                if depth >= 8 {
                    let mut verify_pv = PvLine::new();
                    let verify = negamax(
                        position,
                        context,
                        depth - 1 - reduction,
                        beta - 1,
                        beta,
                        ply,
                        prev_move,
                        false,
                        &mut verify_pv,
                    );
                    if context.should_stop() {
                        return 0;
                    }
                    if verify >= beta {
                        return null_score;
                    }
                } else {
                    return null_score;
                }
            }
        }
    }

    if !root_node && !pv_node && !in_singular && !in_check && depth >= 4 && beta.abs() < MATE_SCORE
    {
        let static_eval = static_eval.unwrap_or_else(|| {
            let (raw_eval, corrected_eval) = static_eval_pair_for_node(position, context, tt_eval);
            static_eval_raw = Some(raw_eval);
            corrected_eval
        });
        let probcut_beta = beta + 110;
        if static_eval >= beta - 60 {
            let raw_captures = position.generate_legal_moves_with_check(true, false);
            let capture_moves = order_captures_with_see(position, raw_captures, tt_move, context);
            for (mv, see_score) in capture_moves {
                if see_score < 0 {
                    continue;
                }
                position.do_move_unchecked(mv).expect("legal capture");
                let mut child_pv = PvLine::new();
                let mut score = -qsearch(
                    position,
                    context,
                    -probcut_beta,
                    -probcut_beta + 1,
                    ply + 1,
                    0,
                    &mut child_pv,
                    false,
                );
                if score >= probcut_beta && !context.should_stop() {
                    child_pv.clear();
                    score = -negamax(
                        position,
                        context,
                        depth - 3,
                        -probcut_beta,
                        -probcut_beta + 1,
                        ply + 1,
                        Some(mv),
                        false,
                        &mut child_pv,
                    );
                }
                position.undo_move();
                if context.should_stop() {
                    return 0;
                }
                if score >= probcut_beta {
                    context.searcher.tt_store(
                        key,
                        (depth - 2) as i16,
                        value_to_tt_score(score, ply),
                        static_eval_raw,
                        mv,
                        Bound::Lower,
                        tt_age,
                    );
                    return score;
                }
            }
        }
    }

    if !root_node && !in_check && !in_singular && tt_move.is_none() && depth >= 5 {
        depth -= 1;
    }

    let mut best_move = Move::NONE;
    let mut best_score = -INF;
    let mut best_pv = PvLine::new();
    let mut searched_quiets: SmallVec<[(Piece, Move); 64]> = SmallVec::new();
    let mut searched_captures: SmallVec<[(Piece, Move, PieceKind); 32]> = SmallVec::new();
    let (prev_piece, prev_to, prev2_piece, prev2_to) = position.previous_move_contexts();
    let pawn_key = position.pawn_hash();
    let killers = context.killer_pair(ply);
    let countermove = prev_move
        .map(|prev| context.heuristics.countermove(prev))
        .unwrap_or(Move::NONE);
    let order_context = MoveOrderContext {
        side_to_move,
        prev_piece,
        prev_to,
        prev2_piece,
        prev2_to,
        pawn_key,
        killers,
        countermove,
        ply,
    };
    let mut move_picker = MainMovePicker::new(position, tt_move, context, &order_context, in_check);

    // `searched_count` is the number of moves that reached a child search;
    // `quiet_count` counts quiet candidates seen by LMP, including skipped ones.
    let mut searched_count: usize = 0;
    let mut quiet_count: usize = 0;
    while let Some(entry) = move_picker.next(position, context, &order_context) {
        if context.should_stop() {
            break;
        }
        let mv = entry.mv;
        if mv == excluded_move {
            continue;
        }
        let move_piece = entry.piece;
        let captured_kind = entry.captured_kind;
        let is_quiet = captured_kind.is_none();
        let gives_check = position.gives_check(mv);
        let quiet_score = entry.history_score;
        let capture_score = entry.history_score;
        let special_quiet = entry.special_quiet;
        let searched_index = searched_count;
        let quiet_index = quiet_count;
        if is_quiet {
            quiet_count += 1;
        }

        if futility_pruning && searched_index > 0 && is_quiet && !gives_check {
            continue;
        }
        if !pv_node && !in_check && is_quiet && !gives_check && depth <= 4 && !special_quiet {
            let mut lmp_limit = (3 + depth * depth) as usize;
            if improving {
                lmp_limit += 2;
            }
            if quiet_index >= lmp_limit && quiet_score <= 0 {
                continue;
            }
        }
        if !pv_node
            && !in_check
            && !is_quiet
            && !gives_check
            && depth <= 5
            && searched_index > 0
            && alpha.abs() < MATE_SCORE
        {
            if let Some(static_eval) = static_eval {
                let margin = capture_score + 90 * depth;
                if static_eval + margin <= alpha && entry.see_score < 0 {
                    continue;
                }
            }
        }

        let mut extension = 0;
        if mv == tt_move
            && ENABLE_SINGULAR_EXTENSION
            && !in_singular
            && !root_node
            && !in_check
            && depth >= 8
            && matches!(tt_bound, Bound::Lower | Bound::Exact)
            && tt_depth >= depth as i16 - 3
            && tt_score.abs() < MATE_SCORE
            && tt_score >= alpha - 60
        {
            let singular_beta = (tt_score - (32 + 8 * depth)).max(-MATE_SCORE + 1);
            let singular_depth = (depth - 1) / 2;
            context.excluded_moves[ply as usize] = tt_move;
            let mut singular_pv = PvLine::new();
            let singular_score = negamax(
                position,
                context,
                singular_depth,
                singular_beta - 1,
                singular_beta,
                ply,
                prev_move,
                false,
                &mut singular_pv,
            );
            context.excluded_moves[ply as usize] = Move::NONE;
            if context.should_stop() {
                break;
            }
            if singular_score < singular_beta {
                #[cfg(test)]
                {
                    context.singular_extensions += 1;
                }
                extension = 1;
            }
        }
        if context.should_stop() {
            break;
        }

        position
            .do_move_with_check_hint(mv, gives_check)
            .expect("legal move");
        let mut child_pv = PvLine::new();
        let score = if searched_index == 0 {
            -negamax(
                position,
                context,
                depth - 1 + extension,
                -beta,
                -alpha,
                ply + 1,
                Some(mv),
                true,
                &mut child_pv,
            )
        } else {
            let mut search_depth = depth - 1 + extension;
            let mut reduced = false;
            if depth >= 3 && searched_index >= 3 && is_quiet && !in_check {
                let mut reduction = lmr_reduction(depth, searched_index as i32);
                if special_quiet {
                    reduction -= 1;
                }
                if mv == countermove {
                    reduction -= 1;
                }
                if gives_check {
                    reduction -= 1;
                }
                if improving {
                    reduction -= 1;
                } else if !pv_node && quiet_score <= 0 {
                    reduction += 1;
                }
                reduction -= (quiet_score / 4096).clamp(-1, 1);
                reduction = reduction.clamp(0, (depth - 2).max(0));
                if reduction > 0 {
                    search_depth = (depth - 1 - reduction).max(1);
                    reduced = true;
                }
            } else if !pv_node
                && !in_check
                && !is_quiet
                && !gives_check
                && entry.see_score < 0
                && depth >= 4
                && searched_index >= 4
            {
                search_depth = (depth - 2).max(1);
                reduced = true;
            }

            let mut score = -negamax(
                position,
                context,
                search_depth,
                -alpha - 1,
                -alpha,
                ply + 1,
                Some(mv),
                true,
                &mut child_pv,
            );

            if reduced && score > alpha {
                child_pv.clear();
                score = -negamax(
                    position,
                    context,
                    depth - 1 + extension,
                    -alpha - 1,
                    -alpha,
                    ply + 1,
                    Some(mv),
                    true,
                    &mut child_pv,
                );
            }

            if score > alpha && score < beta {
                child_pv.clear();
                score = -negamax(
                    position,
                    context,
                    depth - 1 + extension,
                    -beta,
                    -alpha,
                    ply + 1,
                    Some(mv),
                    true,
                    &mut child_pv,
                );
            }
            score
        };
        position.undo_move();

        if context.should_stop() {
            return 0;
        }

        if score > best_score {
            best_score = score;
            best_move = mv;
            best_pv.clear();
            best_pv.push(mv);
            best_pv.extend(child_pv);
        }
        alpha = alpha.max(score);
        searched_count += 1;
        if alpha >= beta {
            context.beta_cuts += 1;
            if is_quiet {
                context.store_killer(ply, mv);
                context.heuristics.record_quiet_cutoff(
                    position.side_to_move(),
                    prev_move,
                    prev_piece,
                    prev_to,
                    prev2_piece,
                    prev2_to,
                    pawn_key,
                    ply,
                    move_piece,
                    mv,
                    &searched_quiets,
                    (depth * depth).max(1),
                );
            } else if let Some(captured_kind) = captured_kind {
                context.heuristics.record_capture_cutoff(
                    move_piece,
                    mv,
                    captured_kind,
                    &searched_captures,
                    (depth * depth).max(1),
                );
            }
            break;
        }
        if is_quiet {
            searched_quiets.push((move_piece, mv));
        } else if let Some(captured_kind) = captured_kind {
            searched_captures.push((move_piece, mv, captured_kind));
        }
    }

    // A stop before the main loop searches a move leaves best_score at -INF.
    // Do not publish an incomplete PV or store that sentinel in the TT, where
    // later searches could consume it as a valid bound.
    if context.should_stop() {
        return 0;
    }
    *pv = best_pv;
    if !in_singular {
        let bound = if best_score <= original_alpha {
            Bound::Upper
        } else if best_score >= beta {
            Bound::Lower
        } else {
            Bound::Exact
        };
        context.searcher.tt_store(
            key,
            depth as i16,
            value_to_tt_score(best_score, ply),
            static_eval_raw,
            best_move,
            bound,
            tt_age,
        );

        let quiet_best = best_move.is_none() || position.piece_at(best_move.to()).is_none();
        if !in_check && quiet_best && best_score.abs() < MATE_SCORE {
            let raw_eval = static_eval_raw
                .unwrap_or_else(|| static_eval_pair_for_node(position, context, tt_eval).0);
            let bound_compatible = match bound {
                Bound::Exact => true,
                Bound::Lower => best_score > raw_eval,
                Bound::Upper => best_score < raw_eval,
            };
            if bound_compatible {
                let delta = (best_score - raw_eval).clamp(-256, 256);
                let bonus = (delta * depth.max(1) / 2).clamp(-128, 128);
                context
                    .heuristics
                    .update_correction(position.pawn_hash(), side_to_move, bonus);
            }
        }
    }
    best_score
}

// `terminal_checked` marks calls on a position whose repetition, 120-move
// draw, and stalemate outcomes the caller already resolved at this ply,
// such as depth exhaustion and razoring handoffs from negamax.
fn qsearch(
    position: &mut Position,
    context: &mut SearchContext,
    mut alpha: i32,
    beta: i32,
    ply: u8,
    checks_left: u8,
    pv: &mut PvLine,
    terminal_checked: bool,
) -> i32 {
    context.visit_qnode(ply);
    if context.should_stop() {
        return 0;
    }
    if !terminal_checked {
        if let Some(result) = position.repetition_outcome(ply as usize) {
            match result {
                RepetitionResult::Win => return MATE - ply as i32,
                RepetitionResult::Lose => return -MATE + ply as i32,
                RepetitionResult::Draw => return 0,
                RepetitionResult::None => {}
            }
        }
        if position.is_draw() {
            return 0;
        }
    }

    let in_check = position.side_in_check();
    if !terminal_checked && !position.has_legal_moves_with_check(in_check) {
        pv.clear();
        return -MATE + i32::from(ply);
    }

    let original_alpha = alpha;
    let key = position.key();
    if ply >= MAX_SEARCH_DEPTH {
        pv.clear();
        return if in_check {
            0
        } else {
            static_eval_pair_for_node(position, context, None).1
        };
    }
    let tt_depth = if in_check || checks_left > 0 {
        TT_QSEARCH_CHECKS_DEPTH
    } else {
        TT_QSEARCH_NO_CHECKS_DEPTH
    };
    let tt_age = context.searcher.tt_age.load(AtomicOrdering::Relaxed);
    let mut tt_move = Move::NONE;
    let mut tt_eval = None;
    if let Some(entry) = context.searcher.tt_probe(key) {
        context.tthits += 1;
        tt_move = entry.best_move;
        tt_eval = entry.has_eval.then_some(entry.eval);
        let tt_score = tt_score_to_value(entry.score, ply);
        if entry.depth >= tt_depth {
            match entry.bound {
                Bound::Exact => return tt_score,
                Bound::Lower if tt_score >= beta => return tt_score,
                Bound::Upper if tt_score <= alpha => return tt_score,
                _ => {}
            }
        }
    }

    if in_check {
        let mut evasions = position.generate_legal_moves_with_check(false, true);
        if evasions.is_empty() {
            pv.clear();
            return -MATE + ply as i32;
        }

        order_moves(position, &mut evasions, tt_move, context, ply);
        let mut best_score = -INF;
        let mut best_move = Move::NONE;
        let mut best_pv = PvLine::new();
        for mv in evasions {
            if context.should_stop() {
                break;
            }
            position.do_move_unchecked(mv).expect("legal evasion");
            let mut child_pv = PvLine::new();
            let score = -qsearch(
                position,
                context,
                -beta,
                -alpha,
                ply + 1,
                checks_left.saturating_sub(1),
                &mut child_pv,
                false,
            );
            position.undo_move();
            if context.should_stop() {
                return 0;
            }
            if score > best_score {
                best_score = score;
                best_move = mv;
                best_pv.clear();
                best_pv.push(mv);
                best_pv.extend(child_pv);
            }
            alpha = alpha.max(score);
            if alpha >= beta {
                context.beta_cuts += 1;
                break;
            }
        }
        if context.should_stop() {
            return 0;
        }
        *pv = best_pv;
        if !context.should_stop() {
            let bound = if best_score <= original_alpha {
                Bound::Upper
            } else if best_score >= beta {
                Bound::Lower
            } else {
                Bound::Exact
            };
            context.searcher.tt_store(
                key,
                tt_depth,
                value_to_tt_score(best_score, ply),
                None,
                best_move,
                bound,
                tt_age,
            );
        }
        return best_score;
    }

    let (raw_eval, stand_pat) = static_eval_pair_for_node(position, context, tt_eval);
    if stand_pat >= beta {
        context.searcher.tt_store(
            key,
            tt_depth,
            value_to_tt_score(stand_pat, ply),
            Some(raw_eval),
            Move::NONE,
            Bound::Lower,
            tt_age,
        );
        return stand_pat;
    }
    alpha = alpha.max(stand_pat);

    let raw_captures = position.generate_legal_moves_with_check(true, false);
    // Stalemate was already ruled out at entry, so empty captures here mean
    // only quiet moves remain; they are unsearchable without check budget.
    if raw_captures.is_empty() && checks_left == 0 {
        pv.clear();
        return stand_pat;
    }

    let moves = order_captures_with_see(position, raw_captures, tt_move, context);
    if stand_pat >= beta - 110 {
        for &(mv, see_score) in &moves {
            if see_score < 0 {
                continue;
            }
            position.do_move_unchecked(mv).expect("legal capture");
            let mut child_pv = PvLine::new();
            let score = -qsearch(
                position,
                context,
                -(beta + 110),
                -(beta + 109),
                ply + 1,
                checks_left.saturating_sub(1),
                &mut child_pv,
                false,
            );
            position.undo_move();
            if score >= beta + 110 {
                if !context.should_stop() {
                    context.searcher.tt_store(
                        key,
                        tt_depth,
                        value_to_tt_score(score, ply),
                        Some(raw_eval),
                        mv,
                        Bound::Lower,
                        tt_age,
                    );
                }
                return score;
            }
        }
    }

    let mut best_score = stand_pat;
    let mut best_move = Move::NONE;
    let mut best_pv = PvLine::new();
    for (mv, see_score) in moves {
        if context.should_stop() {
            break;
        }
        // SEE excludes illegal recaptures, so any immediate mating capture
        // has no legal recapture and therefore a positive SEE score.
        if see_score < 0 {
            continue;
        }
        position.do_move_unchecked(mv).expect("legal capture");
        let mut child_pv = PvLine::new();
        let score = -qsearch(
            position,
            context,
            -beta,
            -alpha,
            ply + 1,
            checks_left.saturating_sub(1),
            &mut child_pv,
            false,
        );
        position.undo_move();
        if context.should_stop() {
            return 0;
        }
        if score > best_score {
            best_score = score;
            best_move = mv;
            best_pv.clear();
            best_pv.push(mv);
            best_pv.extend(child_pv);
        }
        alpha = alpha.max(score);
        if alpha >= beta {
            context.beta_cuts += 1;
            break;
        }
    }
    if context.should_stop() {
        return 0;
    }
    if checks_left > 0 && alpha < beta {
        let mut quiet_checks = position.generate_legal_quiet_checks_with_check(false);
        order_moves(position, &mut quiet_checks, Move::NONE, context, ply);
        for (index, mv) in quiet_checks.into_iter().enumerate() {
            if context.should_stop() {
                break;
            }
            position
                .do_move_with_check_hint(mv, true)
                .expect("legal quiet check");
            // History ordering must not hide an immediate mate beyond the
            // recursive candidate budget. Let qsearch apply repetition and
            // draw rules to terminal children instead of assuming a mate here.
            if index >= QSEARCH_MAX_QUIET_CHECKS && position.has_legal_moves_with_check(true) {
                position.undo_move();
                continue;
            }
            #[cfg(test)]
            if index < QSEARCH_MAX_QUIET_CHECKS {
                context.quiet_checks_searched += 1;
            }
            let mut child_pv = PvLine::new();
            let score = -qsearch(
                position,
                context,
                -beta,
                -alpha,
                ply + 1,
                0,
                &mut child_pv,
                false,
            );
            position.undo_move();
            if context.should_stop() {
                return 0;
            }
            if score > best_score {
                best_score = score;
                best_move = mv;
                best_pv.clear();
                best_pv.push(mv);
                best_pv.extend(child_pv);
            }
            alpha = alpha.max(score);
            if alpha >= beta {
                context.beta_cuts += 1;
                break;
            }
        }
        if context.should_stop() {
            return 0;
        }
    }
    *pv = best_pv;
    if !context.should_stop() {
        let bound = if best_score <= original_alpha {
            Bound::Upper
        } else if best_score >= beta {
            Bound::Lower
        } else {
            Bound::Exact
        };
        context.searcher.tt_store(
            key,
            tt_depth,
            value_to_tt_score(best_score, ply),
            Some(raw_eval),
            best_move,
            bound,
            tt_age,
        );
    }
    best_score
}

fn static_eval_pair_for_node(
    position: &mut Position,
    context: &SearchContext,
    tt_eval: Option<i32>,
) -> (i32, i32) {
    if let Some(raw) = tt_eval {
        return (raw, context.corrected_static_eval(position, raw));
    }
    let raw = context
        .searcher
        .evaluate_score(position)
        .unwrap_or_else(|_| material_eval(position));
    (raw, context.corrected_static_eval(position, raw))
}

fn order_moves(
    position: &Position,
    moves: &mut [Move],
    tt_move: Move,
    context: &SearchContext,
    ply: u8,
) {
    if moves.len() <= 1 {
        return;
    }
    let killers = context.killer_pair(ply);
    let side = position.side_to_move();
    let (prev_piece, prev_to, prev2_piece, prev2_to) = position.previous_move_contexts();
    let pawn_key = position.pawn_hash();
    let heuristics = &context.heuristics;
    let countermove = position
        .last_move()
        .map(|prev| heuristics.countermove(prev))
        .unwrap_or(Move::NONE);
    moves.sort_by_cached_key(|mv| {
        let mut score = 0_i32;
        if *mv == tt_move {
            score += 100_000;
        }
        if let Some(captured) = position.piece_at(mv.to()) {
            let moved = position.piece_at(mv.from()).expect("move piece");
            let see_score = capture_order_see_score(position, moved, *mv, captured.kind);
            score += 20_000 + piece_value(captured.kind) * 16 - piece_value(moved.kind) / 8
                + see_score * 4
                + heuristics.capture_history_score(moved, *mv, captured.kind) * 2;
            if see_score < 0 {
                score += see_score * 8;
            }
        } else {
            let moved = position.piece_at(mv.from()).expect("move piece");
            if *mv == killers[0] {
                score += 9_000;
            } else if *mv == killers[1] {
                score += 8_000;
            }
            if *mv == countermove {
                score += 7_000;
            }
            score += heuristics.history_score(side, *mv)
                + heuristics.continuation_score(prev_piece, prev_to, moved, *mv) * 2
                + heuristics.continuation_score(prev2_piece, prev2_to, moved, *mv)
                + heuristics.low_ply_score(ply, *mv) * 2
                + heuristics.pawn_history_score(pawn_key, moved, *mv) * 2;
            // Keep tactical safety independent of learned history: otherwise LMR can give a
            // hanging high-value move an artificially shallow search and promote it into the TT.
            // Pawns (value 80) can never be attacked by a cheaper piece (min SEE attacker is 100).
            let mover_value = piece_value(moved.kind);
            if mover_value > 100 {
                let enemy = side.opposite();
                let from_threatened = position.has_attacker_below(mv.from(), enemy, mover_value);
                let to_threatened = moved.kind != PieceKind::King
                    && position.has_attacker_below_after_quiet(mv.to(), enemy, *mv, mover_value);
                if to_threatened {
                    score -= 96;
                }
                if from_threatened && !to_threatened {
                    score += 128;
                }
            }
        }
        -score
    });
}

fn main_move_entry(
    position: &Position,
    mv: Move,
    tt_move: Move,
    heuristics: &SearchHeuristics,
    order_context: &MoveOrderContext,
    in_check: bool,
    cached_from: &mut Option<(Square, bool)>,
) -> MoveEntry {
    let piece = position.piece_at(mv.from()).expect("move piece");
    let captured_kind = position.piece_at(mv.to()).map(|captured| captured.kind);
    let history_score;
    let mut see_score = 0;
    let mut order_score = 0_i32;

    if mv == tt_move {
        order_score += 100_000;
    }

    if let Some(captured_kind) = captured_kind {
        let captured_value = piece_value(captured_kind);
        see_score = capture_order_see_score(position, piece, mv, captured_kind);
        let cap_hist = heuristics.capture_history_score(piece, mv, captured_kind);
        history_score = captured_value + cap_hist;
        order_score += 20_000 + captured_value * 16 - piece_value(piece.kind) / 8
            + see_score * 4
            + cap_hist * 2;
        if see_score < 0 {
            order_score += see_score * 8;
        }
    } else {
        if mv == order_context.killers[0] {
            order_score += 9_000;
        } else if mv == order_context.killers[1] {
            order_score += 8_000;
        }
        if mv == order_context.countermove {
            order_score += 7_000;
        }
        history_score = heuristics.history_score(order_context.side_to_move, mv)
            + heuristics.continuation_score(
                order_context.prev_piece,
                order_context.prev_to,
                piece,
                mv,
            ) * 2
            + heuristics.continuation_score(
                order_context.prev2_piece,
                order_context.prev2_to,
                piece,
                mv,
            )
            + heuristics.low_ply_score(order_context.ply, mv) * 2
            + heuristics.pawn_history_score(order_context.pawn_key, piece, mv) * 2;
        order_score += history_score;

        // This is also used by the staged main picker, not only the fallback sorter above.
        // Pawns (value 80) can never be attacked by a cheaper piece (min SEE attacker is 100).
        // When not in check, our king is not attacked so `from_threatened` is also false.
        let mover_value = piece_value(piece.kind);
        if mover_value > 100 && (in_check || piece.kind != PieceKind::King) {
            let enemy = order_context.side_to_move.opposite();
            let from_threatened = match *cached_from {
                Some((sq, threatened)) if sq == mv.from() => threatened,
                _ => {
                    let threatened = position.has_attacker_below(mv.from(), enemy, mover_value);
                    *cached_from = Some((mv.from(), threatened));
                    threatened
                }
            };
            let to_threatened = piece.kind != PieceKind::King
                && position.has_attacker_below_after_quiet(mv.to(), enemy, mv, mover_value);
            if to_threatened {
                order_score -= 96;
            }
            if from_threatened && !to_threatened {
                order_score += 128;
            }
        }
    }

    MoveEntry {
        mv,
        piece,
        captured_kind,
        special_quiet: captured_kind.is_none()
            && (mv == order_context.killers[0]
                || mv == order_context.killers[1]
                || mv == order_context.countermove),
        see_score: see_score as i16,
        history_score,
        order_score,
    }
}

fn order_captures_with_see(
    position: &Position,
    moves: MoveList,
    tt_move: Move,
    context: &SearchContext,
) -> SmallVec<[(Move, i32); 32]> {
    if moves.is_empty() {
        return SmallVec::new();
    }
    if moves.len() == 1 {
        let mv = moves[0];
        let see_score = match (position.piece_at(mv.from()), position.piece_at(mv.to())) {
            (Some(moved), Some(captured)) => {
                capture_order_see_score(position, moved, mv, captured.kind)
            }
            _ => 0,
        };
        let mut out = SmallVec::new();
        out.push((mv, see_score));
        return out;
    }
    let heuristics = &context.heuristics;
    let mut scored: SmallVec<[(Move, i32, i32); 32]> = moves
        .into_iter()
        .map(|mv| {
            let mut score = if mv == tt_move { 100_000 } else { 0 };
            let Some(captured) = position.piece_at(mv.to()) else {
                return (mv, 0, score);
            };
            let moved = position.piece_at(mv.from()).expect("capture piece");
            let see_score = capture_order_see_score(position, moved, mv, captured.kind);
            score += 20_000 + piece_value(captured.kind) * 16 - piece_value(moved.kind) / 8
                + see_score * 4
                + heuristics.capture_history_score(moved, mv, captured.kind) * 2;
            if see_score < 0 {
                score += see_score * 8;
            }
            (mv, see_score, score)
        })
        .collect();
    scored.sort_by_key(|&(_, _, score)| Reverse(score));
    scored.into_iter().map(|(mv, see, _)| (mv, see)).collect()
}

fn capture_order_see_score(
    position: &Position,
    moved: crate::board::Piece,
    mv: Move,
    captured: PieceKind,
) -> i32 {
    let material_delta = piece_value(captured) - piece_value(moved.kind);
    if material_delta >= 0 {
        material_delta
    } else {
        position.see_legal_capture(mv)
    }
}

fn piece_value(kind: PieceKind) -> i32 {
    match kind {
        PieceKind::Rook => 1200,
        PieceKind::Advisor => 220,
        PieceKind::Cannon => 640,
        PieceKind::Pawn => 80,
        PieceKind::Knight => 550,
        PieceKind::Bishop => 200,
        PieceKind::King => 10_000,
    }
}

fn adjusted_nnue_raw(position: &Position, psqt: i32, positional: i32) -> i32 {
    let delta = (non_pawn_material_for(position, Color::White)
        - non_pawn_material_for(position, Color::Black))
    .abs();
    let entertainment = if delta <= NNUE_ENTERTAINMENT_NPM_DELTA {
        7
    } else {
        0
    };
    let material_weight = 128 - entertainment;
    let positional_weight = 128 + entertainment;
    (material_weight * psqt + positional_weight * positional) / 128
}

fn adjust_nnue_score(position: &Position, score: i32) -> i32 {
    let scale =
        903 + 32 * piece_count(position, PieceKind::Pawn) + 32 * non_pawn_material(position) / 1024;
    score * scale / 1024
}

// Both evaluation paths must share this exact composition so score-only
// search and diagnostic traces never drift apart.
fn nnue_adjusted_score(position: &Position, psqt: i32, positional: i32) -> i32 {
    adjust_nnue_score(position, adjusted_nnue_raw(position, psqt, positional) / 16)
}

fn non_pawn_material(position: &Position) -> i32 {
    let mut total = 0;
    for side in Color::ALL {
        total += non_pawn_material_for(position, side);
    }
    total
}

fn non_pawn_material_for(position: &Position, side: Color) -> i32 {
    [
        PieceKind::Rook,
        PieceKind::Knight,
        PieceKind::Cannon,
        PieceKind::Advisor,
        PieceKind::Bishop,
    ]
    .iter()
    .map(|kind| piece_value(*kind) * position.piece_counts()[side.index()][kind.index()] as i32)
    .sum()
}

fn attacking_material_for(position: &Position, side: Color) -> i32 {
    let counts = &position.piece_counts()[side.index()];
    piece_value(PieceKind::Rook) * i32::from(counts[PieceKind::Rook.index()])
        + piece_value(PieceKind::Cannon) * i32::from(counts[PieceKind::Cannon.index()])
        + piece_value(PieceKind::Knight) * i32::from(counts[PieceKind::Knight.index()])
}

fn null_move_material_ok(position: &Position) -> bool {
    // Zugzwang is common in Xiangqi endings without attacking pieces (pawn-only,
    // defender-only, or lone minor piece endings). Require at least a rook or
    // two minor attacking pieces (knights/cannons) for the side to move.
    attacking_material_for(position, position.side_to_move()) >= 1_100
}

fn piece_count(position: &Position, kind: PieceKind) -> i32 {
    Color::ALL
        .iter()
        .map(|side| position.piece_counts()[side.index()][kind.index()] as i32)
        .sum()
}

fn material_eval(position: &Position) -> i32 {
    let mut white = 0_i32;
    let mut black = 0_i32;
    for side in Color::ALL {
        for kind in PieceKind::ALL {
            let value =
                piece_value(kind) * position.piece_counts()[side.index()][kind.index()] as i32;
            match side {
                Color::White => white += value,
                Color::Black => black += value,
            }
        }
    }
    let score = white - black;
    if position.side_to_move() == Color::White {
        score
    } else {
        -score
    }
}

fn normalize_option_name(name: &str) -> String {
    name.split_whitespace()
        .map(|part| part.to_ascii_lowercase())
        .collect::<Vec<_>>()
        .join(" ")
}

#[inline(always)]
fn update_history_entry(entry: &mut i16, bonus: i32) {
    let bonus = bonus.clamp(-MAX_HISTORY, MAX_HISTORY);
    let cur = i32::from(*entry);
    *entry = (cur + bonus - (cur * bonus.abs() / MAX_HISTORY)) as i16;
}

fn correction_index(key: u64) -> usize {
    key as usize & (CORRECTION_HISTORY_SIZE - 1)
}

fn piece_index(piece: crate::board::Piece) -> usize {
    piece.color.index() * 7 + piece.kind.index()
}

fn pawn_history_index(key: u64) -> usize {
    key as usize & (PAWN_HISTORY_SIZE - 1)
}

fn history_index(color: Color, mv: Move) -> usize {
    color.index() * BOARD_LEN * BOARD_LEN + mv.from().index() * BOARD_LEN + mv.to().index()
}

fn continuation_index(
    prev_piece: crate::board::Piece,
    prev_to: crate::board::Square,
    current_piece: crate::board::Piece,
    mv: Move,
) -> usize {
    (((piece_index(prev_piece) * BOARD_LEN + prev_to.index()) * 14 + piece_index(current_piece))
        * BOARD_LEN)
        + mv.to().index()
}

fn low_ply_index(ply: u8, mv: Move) -> usize {
    (ply as usize * BOARD_LEN + mv.from().index()) * BOARD_LEN + mv.to().index()
}

fn pawn_history_score_index(key: u64, piece: crate::board::Piece, mv: Move) -> usize {
    (pawn_history_index(key) * 14 + piece_index(piece)) * BOARD_LEN + mv.to().index()
}

fn capture_history_index(piece: crate::board::Piece, mv: Move, captured: PieceKind) -> usize {
    (piece_index(piece) * BOARD_LEN + mv.to().index()) * 7 + captured.index()
}

fn correction_entry_index(key: u64, color: Color) -> usize {
    correction_index(key) * 2 + color.index()
}

fn round_down_power_of_two(value: usize) -> usize {
    let mut power = 1_usize;
    while power * 2 <= value {
        power *= 2;
    }
    power
}

fn lmr_reduction(depth: i32, move_count: i32) -> i32 {
    if depth <= 1 || move_count <= 1 {
        return 0;
    }
    let depth = (depth as usize).min(LMR_TABLE_SIZE - 1);
    let move_count = (move_count as usize).min(LMR_TABLE_SIZE - 1);
    i32::from(lmr_table()[depth][move_count])
}

fn lmr_table() -> &'static [[u8; LMR_TABLE_SIZE]; LMR_TABLE_SIZE] {
    static TABLE: OnceLock<[[u8; LMR_TABLE_SIZE]; LMR_TABLE_SIZE]> = OnceLock::new();
    TABLE.get_or_init(|| {
        let mut table = [[0_u8; LMR_TABLE_SIZE]; LMR_TABLE_SIZE];
        for (depth, row) in table.iter_mut().enumerate().skip(2) {
            for (move_count, reduction) in row.iter_mut().enumerate().skip(2) {
                *reduction =
                    (0.75 + f64::ln(depth as f64) * f64::ln(move_count as f64) / 2.25) as u8;
            }
        }
        table
    })
}

fn sort_root_lines(lines: &mut [RootLine]) {
    lines.sort_by(|left, right| right.score.cmp(&left.score));
}

fn merge_root_lines(existing: &mut [RootLine], updates: &[RootLine]) {
    for line in &mut *existing {
        if let Some(updated) = updates.iter().find(|candidate| candidate.mv == line.mv) {
            *line = updated.clone();
        }
    }
    sort_root_lines(existing);
}

fn tt_score_to_value(score: i32, ply: u8) -> i32 {
    if score < -MATE_SCORE {
        score + i32::from(ply)
    } else if score > MATE_SCORE {
        score - i32::from(ply)
    } else {
        score
    }
}

fn value_to_tt_score(score: i32, ply: u8) -> i32 {
    if score < -MATE_SCORE {
        score - i32::from(ply)
    } else if score > MATE_SCORE {
        score + i32::from(ply)
    } else {
        score
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct SearchBudget {
    soft_limit: Option<Duration>,
    hard_limit: Option<Duration>,
}

fn compute_search_budget(side: Color, options: &Options, limits: &SearchLimits) -> SearchBudget {
    if limits.infinite || limits.ponder {
        return SearchBudget::default();
    }

    if let Some(move_time) = limits.move_time {
        return SearchBudget {
            soft_limit: Some(move_time),
            hard_limit: Some(move_time),
        };
    }

    let (time_left, increment) = match side {
        Color::White => (limits.white_time, limits.white_inc),
        Color::Black => (limits.black_time, limits.black_inc),
    };
    let Some(mut remaining) = time_left else {
        return SearchBudget::default();
    };
    let inc = increment.unwrap_or_default();
    if remaining > options.move_overhead {
        remaining = remaining.saturating_sub(options.move_overhead);
    } else if remaining > Duration::from_millis(10) {
        remaining = Duration::from_millis(10);
    }

    let moves_to_go = limits.moves_to_go.unwrap_or(30).clamp(8, 60);
    let base = div_duration(remaining, moves_to_go);
    let mut soft = base + scale_duration(inc, 7, 10) + scale_duration(remaining, 1, 80);
    soft = soft.max(Duration::from_millis(25));

    let max_by_remaining = scale_duration(remaining, 8, 10);
    soft = soft.min(max_by_remaining);

    let mut hard = max_by_remaining.min(scale_duration(soft, 3, 1));
    if hard < soft {
        hard = soft;
    }

    SearchBudget {
        soft_limit: Some(soft),
        hard_limit: Some(hard),
    }
}

fn scale_duration(duration: Duration, numerator: u32, denominator: u32) -> Duration {
    duration_from_nanos(
        duration.as_nanos().saturating_mul(u128::from(numerator)) / u128::from(denominator.max(1)),
    )
}

fn div_duration(duration: Duration, denominator: u32) -> Duration {
    duration_from_nanos(duration.as_nanos() / u128::from(denominator.max(1)))
}

fn duration_from_nanos(nanos: u128) -> Duration {
    let max_nanos = u128::from(u64::MAX) * 1_000_000_000 + 999_999_999;
    let nanos = nanos.min(max_nanos);
    let secs = (nanos / 1_000_000_000) as u64;
    let subsec_nanos = (nanos % 1_000_000_000) as u32;
    Duration::new(secs, subsec_nanos)
}

fn duration_reached_fraction(
    elapsed: Duration,
    limit: Duration,
    numerator: u32,
    denominator: u32,
) -> bool {
    elapsed.as_nanos().saturating_mul(u128::from(denominator))
        >= limit.as_nanos().saturating_mul(u128::from(numerator))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::STARTPOS_FEN;
    use std::sync::{Arc, Mutex};

    #[test]
    fn evaluation_preserves_baseline_scores_across_null_moves() {
        let searcher = Searcher::new().unwrap();
        // Scores captured from 75a7e20 with the default NNUE network.
        for (fen, white_score, black_score) in [
            (STARTPOS_FEN, 172, 172),
            (
                "2bakab2/4n4/3c1r3/p1p1p1p1p/2n6/3R5/P1P1P1P1P/2N1C4/4A4/2BAK4 w - - 0 1",
                -1692,
                1971,
            ),
            ("4k4/3R5/9/4P4/9/9/9/5K3/9/9 w - - 0 1", 3131, -2872),
        ] {
            let mut position = Position::from_fen(fen).unwrap();
            for (expected, white_perspective) in
                [(white_score, white_score), (black_score, -black_score)]
            {
                let details = searcher.evaluate(&mut position);
                assert_eq!(details.final_score, expected, "fen={}", position.to_fen());
                assert_eq!(details.white_perspective, white_perspective);
                assert!(details.error.is_none());
                let (details, trace) = searcher.evaluate_trace(&mut position).unwrap();
                assert_eq!(details.final_score, expected);
                assert_eq!(trace.final_score, expected);
                assert_eq!(trace.white_perspective, white_perspective);
                position.do_null_move();
            }
            assert!(position.undo_null_move());
            assert!(position.undo_null_move());
            assert_eq!(position.to_fen(), fen);
            assert_eq!(searcher.evaluate(&mut position).final_score, white_score);
        }
    }

    #[test]
    fn search_finds_legal_move() {
        let searcher = Searcher::new().unwrap();
        let position = Position::from_fen(STARTPOS_FEN).unwrap();
        let report = searcher.search(
            &position,
            SearchLimits {
                depth: Some(2),
                ..SearchLimits::default()
            },
            None,
        );
        assert!(!report.best_move.is_none());
        assert_eq!(report.depth, 2);
        assert_eq!(report.pv.first().copied(), Some(report.best_move));
    }

    #[test]
    fn partial_root_results_preserve_undispatched_moves() {
        let square = |index| Square::from_index(index);
        let move_a = Move::new(square(0), square(1));
        let move_b = Move::new(square(2), square(3));
        let move_c = Move::new(square(4), square(5));
        let mut existing = vec![
            RootLine {
                mv: move_a,
                score: 10,
                pv: vec![move_a],
            },
            RootLine {
                mv: move_b,
                score: 20,
                pv: vec![move_b],
            },
            RootLine {
                mv: move_c,
                score: 30,
                pv: vec![move_c],
            },
        ];
        let updates = vec![RootLine {
            mv: move_a,
            score: 40,
            pv: vec![move_a, move_b],
        }];

        merge_root_lines(&mut existing, &updates);

        assert_eq!(existing.len(), 3);
        assert_eq!(existing[0].mv, move_a);
        assert_eq!(existing[0].score, 40);
        assert_eq!(existing[1].mv, move_c);
        assert_eq!(existing[1].score, 30);
        assert_eq!(existing[2].mv, move_b);
        assert_eq!(existing[2].score, 20);
    }

    #[test]
    fn lmr_reduction_handles_large_inputs() {
        for (depth, move_count) in [(10, 128), (128, 10), (128, 128), (255, 255)] {
            let depth = depth.min((LMR_TABLE_SIZE - 1) as i32);
            let move_count = move_count.min((LMR_TABLE_SIZE - 1) as i32);
            let expected =
                (0.75 + f64::ln(depth as f64) * f64::ln(move_count as f64) / 2.25) as i32;
            assert_eq!(lmr_reduction(depth, move_count), expected);
        }
    }

    #[test]
    fn lmr_table_matches_formula_on_search_domain() {
        for depth in 2..LMR_TABLE_SIZE as i32 {
            for move_count in 2..LMR_TABLE_SIZE as i32 {
                let expected =
                    (0.75 + f64::ln(depth as f64) * f64::ln(move_count as f64) / 2.25) as i32;
                assert_eq!(lmr_reduction(depth, move_count), expected);
            }
        }
    }

    #[test]
    fn search_reports_loss_when_root_has_no_moves() {
        let searcher = Searcher::new().unwrap();
        let position = Position::from_fen("4k4/9/9/9/9/9/9/9/9/3RKR3 b - - 0 1").unwrap();

        assert!(position.legal_moves().is_empty());
        let report = searcher.search(
            &position,
            SearchLimits {
                depth: Some(1),
                ..SearchLimits::default()
            },
            None,
        );

        assert!(report.best_move.is_none());
        assert_eq!(report.score, -MATE);
    }

    #[test]
    fn threaded_search_finds_legal_move() {
        let mut searcher = Searcher::new().unwrap();
        searcher.set_option("Threads", "2").unwrap();
        let position = Position::from_fen(STARTPOS_FEN).unwrap();
        let report = searcher.search(
            &position,
            SearchLimits {
                depth: Some(2),
                ..SearchLimits::default()
            },
            None,
        );
        assert!(!report.best_move.is_none());
        assert_eq!(report.depth, 2);
    }

    #[test]
    fn threaded_search_reports_multipv_lines() {
        let mut searcher = Searcher::new().unwrap();
        searcher.set_option("Threads", "2").unwrap();
        searcher.set_option("MultiPV", "2").unwrap();
        let position = Position::from_fen(STARTPOS_FEN).unwrap();
        let reports = Arc::new(Mutex::new(Vec::new()));
        let reports_for_cb = Arc::clone(&reports);
        let reporter: Reporter = Arc::new(move |report| {
            if report.depth == 2 {
                reports_for_cb.lock().unwrap().push(report);
            }
        });
        let report = searcher.search(
            &position,
            SearchLimits {
                depth: Some(2),
                reporter: Some(reporter),
                ..SearchLimits::default()
            },
            None,
        );
        assert!(!report.best_move.is_none());
        let reports = reports.lock().unwrap();
        assert!(reports.len() >= 2);
        assert_eq!(reports[0].pv_index, 1);
        assert_eq!(reports[1].pv_index, 2);
        assert_eq!(reports[0].best_move, reports[0].pv[0]);
        assert_eq!(reports[1].best_move, reports[1].pv[0]);
    }

    #[test]
    fn parallel_root_search_preserves_partial_candidate_set() {
        let mut searcher = Searcher::without_default_network();
        searcher.set_option("Threads", "2").unwrap();

        let position = Position::default();
        let root_lines = position
            .generate_legal_moves_mut(false)
            .into_iter()
            .map(|mv| RootLine {
                mv,
                // Model finite scores from a prior iteration so soft-limit dispatch can stop.
                score: -10_000,
                pv: vec![mv],
            })
            .collect::<Vec<_>>();
        assert!(root_lines.len() > 2);

        let shared = Arc::new(SharedSearchControl {
            stopper: SearchStopper::default(),
            internal_stop: AtomicBool::new(false),
            start: Instant::now(),
            soft_limit: Some(Duration::ZERO),
            hard_limit: None,
            max_nodes: None,
            global_nodes: AtomicU64::new(0),
        });
        let summary = searcher.search_root_parallel(
            &position,
            &root_lines,
            5,
            -INF,
            INF,
            2,
            0,
            Arc::clone(&shared),
        );

        assert!(summary.lines.len() >= 2);
        assert!(summary.lines.len() < root_lines.len());
        assert!(
            summary
                .lines
                .iter()
                .all(|line| line.pv.first().copied() == Some(line.mv))
        );

        let mut retained = root_lines.clone();
        merge_root_lines(&mut retained, &summary.lines);
        assert_eq!(retained.len(), root_lines.len());
        assert!(
            root_lines
                .iter()
                .all(|line| retained.iter().any(|retained| retained.mv == line.mv))
        );
    }

    #[test]
    fn loop_regression_does_not_prefer_false_repetition_win() {
        let searcher = Searcher::new().unwrap();
        let position =
            Position::from_fen("4k4/9/b2a4c/3N1n2p/9/2P6/P4C2P/4C4/4A4/2BA1K3 w - - 5 2").unwrap();
        let loop_move = position.parse_uci_move("d6f7").unwrap();

        let report = searcher.search(
            &position,
            SearchLimits {
                depth: Some(1),
                ..SearchLimits::default()
            },
            None,
        );

        assert_ne!(report.best_move, loop_move);
    }

    #[test]
    fn hanging_rook_regression_avoids_b3g3() {
        let searcher = Searcher::new().unwrap();
        let mut position = Position::default();
        position
            .apply_uci_moves(
                "h2e2 h9g7 h0g2 i9h9 b2d2 b9c7 b0c2 a9b9 a0b0 b7b3 c3c4 g6g5 \
                 c2d4 b9b4 d4c2 b4b5 c2d4 b5b4 i0h0 h7h3 f0e1 g9e7 d4c6 b4c4 \
                 c6e7 c9e7 b0b3 g5g4 g2i1 h3h5 c0a2 g4g3 e3e4 g7f5"
                    .split_whitespace(),
            )
            .unwrap();
        let hanging_rook = position.parse_uci_move("b3g3").unwrap();

        let report = searcher.search(
            &position,
            SearchLimits {
                depth: Some(13),
                ..SearchLimits::default()
            },
            None,
        );

        assert_ne!(
            report.best_move,
            hanging_rook,
            "score={} pv={}",
            report.score,
            report
                .pv
                .iter()
                .map(|mv| mv.uci())
                .collect::<Vec<_>>()
                .join(" "),
        );
    }

    #[test]
    fn movetime_budget_is_exact() {
        let limits = SearchLimits {
            move_time: Some(Duration::from_millis(1500)),
            ..SearchLimits::default()
        };
        let budget = compute_search_budget(Color::White, &Options::default(), &limits);

        assert_eq!(budget.soft_limit, Some(Duration::from_millis(1500)));
        assert_eq!(budget.hard_limit, Some(Duration::from_millis(1500)));
    }

    fn test_search_context(searcher: &Searcher, max_nodes: Option<u64>) -> SearchContext {
        SearchContext::new(
            searcher.clone(),
            Arc::new(SharedSearchControl {
                stopper: SearchStopper::default(),
                internal_stop: AtomicBool::new(false),
                start: Instant::now(),
                soft_limit: None,
                hard_limit: None,
                max_nodes,
                global_nodes: AtomicU64::new(0),
            }),
        )
    }

    #[test]
    fn stalemate_is_a_loss_at_root_and_inside_search() {
        let searcher = Searcher::without_default_network();
        let mut position = Position::from_fen("4k4/3R1R3/9/9/4P4/9/9/9/9/4K4 b - - 1 1").unwrap();
        assert!(!position.is_in_check(position.side_to_move()));
        assert!(position.legal_moves().is_empty());
        assert_eq!(position.game_result(), RepetitionResult::Lose);

        let report = searcher.search(&position, SearchLimits::default(), None);
        assert!(report.best_move.is_none());
        assert_eq!(report.score, -MATE);

        for depth in [0, 1, 4] {
            for (alpha, beta) in [(-INF, INF), (-100, 0), (-3000, -2999)] {
                let mut context = test_search_context(&searcher, None);
                let mut pv = PvLine::from_slice(&[Move::NONE]);
                assert_eq!(
                    negamax(
                        &mut position,
                        &mut context,
                        depth,
                        alpha,
                        beta,
                        1,
                        None,
                        true,
                        &mut pv,
                    ),
                    -MATE + 1,
                    "depth={depth} window=({alpha}, {beta})"
                );
                assert!(pv.is_empty());
            }
        }
    }

    #[test]
    fn stalemate_takes_precedence_over_tt_and_stand_pat() {
        let searcher = Searcher::without_default_network();
        let mut position = Position::from_fen("4k4/3R1R3/9/9/4P4/9/9/9/9/4K4 b - - 1 1").unwrap();
        searcher.tt_store(
            position.key(),
            20,
            50,
            Some(50),
            Move::NONE,
            Bound::Exact,
            0,
        );

        let mut context = test_search_context(&searcher, None);
        let mut pv = PvLine::from_slice(&[Move::NONE]);
        assert_eq!(
            negamax(
                &mut position,
                &mut context,
                4,
                -1,
                0,
                3,
                None,
                true,
                &mut pv
            ),
            -MATE + 3
        );
        assert!(pv.is_empty());

        for (alpha, beta) in [(-INF, INF), (-3000, -2999)] {
            let mut context = test_search_context(&searcher, None);
            let mut pv = PvLine::from_slice(&[Move::NONE]);
            assert_eq!(
                qsearch(
                    &mut position,
                    &mut context,
                    alpha,
                    beta,
                    3,
                    0,
                    &mut pv,
                    false,
                ),
                -MATE + 3
            );
            assert!(pv.is_empty());
        }
    }

    #[test]
    fn recursive_search_stops_at_the_ply_limit() {
        let searcher = Searcher::without_default_network();
        let quiet_fen = "4k4/3R5/9/4P4/9/9/9/5K3/9/9 w - - 0 1";
        let checked_fen = "4k4/4R4/9/9/9/9/9/9/9/5K3 b - - 0 1";
        let mut quiet = Position::from_fen(quiet_fen).unwrap();
        let quiet_eval = searcher.static_eval_pair(&mut quiet).1;
        assert!(quiet_eval > 0);

        for (fen, in_check, expected) in [(quiet_fen, false, quiet_eval), (checked_fen, true, 0)] {
            let mut position = Position::from_fen(fen).unwrap();
            assert_eq!(position.is_in_check(position.side_to_move()), in_check);
            assert!(position.has_legal_moves());
            for ply in [MAX_SEARCH_DEPTH, MAX_SEARCH_DEPTH + 1, u8::MAX] {
                let mut context = test_search_context(&searcher, None);
                let mut pv = PvLine::from_slice(&[Move::NONE]);
                assert_eq!(
                    negamax(
                        &mut position,
                        &mut context,
                        4,
                        -INF,
                        INF,
                        ply,
                        None,
                        true,
                        &mut pv
                    ),
                    expected,
                );
                assert!(pv.is_empty());
                assert_eq!(context.nodes, 1);
                assert!(searcher.tt_probe(position.key()).is_none());

                let mut context = test_search_context(&searcher, None);
                let mut pv = PvLine::from_slice(&[Move::NONE]);
                assert_eq!(
                    qsearch(
                        &mut position,
                        &mut context,
                        -INF,
                        INF,
                        ply,
                        1,
                        &mut pv,
                        false,
                    ),
                    expected,
                );
                assert!(pv.is_empty());
                assert_eq!(context.nodes, 1);
                assert!(searcher.tt_probe(position.key()).is_none());
                assert_eq!(position.to_fen(), fen);
            }
        }

        let mut trapped = Position::from_fen("4k4/3R1R3/9/9/4P4/9/9/9/9/4K4 b - - 1 1").unwrap();
        let mut context = test_search_context(&searcher, None);
        let mut pv = PvLine::new();
        assert_eq!(
            negamax(
                &mut trapped,
                &mut context,
                4,
                -INF,
                INF,
                MAX_SEARCH_DEPTH,
                None,
                true,
                &mut pv
            ),
            -MATE + i32::from(MAX_SEARCH_DEPTH),
        );
        assert_eq!(
            qsearch(
                &mut trapped,
                &mut context,
                -INF,
                INF,
                MAX_SEARCH_DEPTH,
                1,
                &mut pv,
                false,
            ),
            -MATE + i32::from(MAX_SEARCH_DEPTH),
        );
    }

    #[test]
    fn requested_depth_is_clamped_to_search_buffers() {
        let searcher = Searcher::without_default_network();
        let position = Position::from_fen("4k4/3R3R1/9/9/4P4/9/9/9/9/4K4 w - - 0 1").unwrap();
        let forced = position.parse_uci_move("h8f8").unwrap();
        let ban_moves = position
            .legal_moves()
            .into_iter()
            .filter(|mv| *mv != forced)
            .collect();
        let report = searcher.search(
            &position,
            SearchLimits {
                depth: Some(u8::MAX),
                ban_moves,
                ..SearchLimits::default()
            },
            None,
        );
        assert_eq!(report.depth, MAX_SEARCH_DEPTH);
        assert_eq!(report.best_move, forced);
        assert_eq!(report.score, MATE - 1);
    }

    #[test]
    fn null_move_is_disabled_in_sparse_endings() {
        let pawn_end = Position::from_fen("4k4/9/9/9/9/9/9/9/4P4/4K4 w - - 0 1").unwrap();
        assert!(!null_move_material_ok(&pawn_end));
        let two_pawns = Position::from_fen("4k4/9/4P4/9/4P4/9/9/9/9/4K4 w - - 0 1").unwrap();
        assert!(!null_move_material_ok(&two_pawns));
        let defenders_only =
            Position::from_fen("4k4/9/9/9/4P4/9/4P4/2B1B4/4A4/3AKA3 w - - 0 1").unwrap();
        assert!(!null_move_material_ok(&defenders_only));
        let lone_knight = Position::from_fen("4k4/4a4/9/9/4N4/9/9/9/9/4K4 w - - 0 1").unwrap();
        assert!(!null_move_material_ok(&lone_knight));
        let asymmetric = Position::from_fen("4k4/4p4/4p4/9/9/9/9/9/9/4K4 w - - 0 1").unwrap();
        assert!(!null_move_material_ok(&asymmetric));
        let rook_knight =
            Position::from_fen("4k4/3a5/9/9/4p4/9/4P4/4N4/9/3K1R2c w - - 0 1").unwrap();
        assert!(null_move_material_ok(&rook_knight));
        let two_knights = Position::from_fen("4k4/9/9/9/3NN4/9/9/9/9/4K4 w - - 0 1").unwrap();
        assert!(null_move_material_ok(&two_knights));
        let rich = Position::default();
        assert!(null_move_material_ok(&rich));
    }

    #[test]
    fn qsearch_check_budget_starts_at_deep_leaves() {
        for ply in [1, 3, 8] {
            let searcher = Searcher::without_default_network();
            let mut position =
                Position::from_fen("4k4/3R1R3/2N6/9/4P4/9/9/9/9/4K4 w - - 0 1").unwrap();
            let mut context = test_search_context(&searcher, None);
            let mut pv = PvLine::new();
            let score = negamax(
                &mut position,
                &mut context,
                0,
                -INF,
                INF,
                ply,
                None,
                true,
                &mut pv,
            );
            assert_eq!(score, MATE - i32::from(ply) - 1, "ply={ply}");
            assert!(!pv.is_empty());
        }
    }

    #[test]
    fn qsearch_limits_quiet_check_candidates() {
        let searcher = Searcher::without_default_network();
        let mut position =
            Position::from_fen("4k4/5C3/4N4/C8/9/6R2/9/4R1N2/9/5K3 w - - 0 1").unwrap();
        assert!(position.generate_legal_quiet_checks_mut().len() > QSEARCH_MAX_QUIET_CHECKS);
        let mut context = test_search_context(&searcher, None);
        let mut pv = PvLine::new();
        let _ = qsearch(&mut position, &mut context, -INF, INF, 8, 1, &mut pv, false);
        assert!(context.quiet_checks_searched <= QSEARCH_MAX_QUIET_CHECKS);
    }

    #[test]
    fn qsearch_does_not_truncate_quiet_checks_by_history_order() {
        assert_qsearch_mate_survives_history("4k4/1R7/9/3N5/9/5R3/9/9/9/5K3 w - - 0 1", 4);
        assert_qsearch_mate_survives_history(
            "4k4/5C3/4N4/C8/9/6R2/9/4R1N2/9/5K3 w - - 0 1",
            QSEARCH_MAX_QUIET_CHECKS,
        );
    }

    #[test]
    fn qsearch_overflow_mate_respects_draw_clock() {
        assert_qsearch_mate_survives_history(
            "4k4/5C3/4N4/C8/9/6R2/9/4R1N2/9/5K3 w - - 119 1",
            QSEARCH_MAX_QUIET_CHECKS,
        );
    }

    fn assert_qsearch_mate_survives_history(fen: &str, min_nonmates: usize) {
        let searcher = Searcher::without_default_network();
        let mut position = Position::from_fen(fen).unwrap();
        let mut checks = position.generate_legal_quiet_checks_mut();
        let mut nonmates = 0;
        let mut mates = Vec::new();
        for &mv in &checks {
            position.do_move(mv).unwrap();
            let mate = !position.has_legal_moves();
            position.undo_move();
            if mate {
                mates.push(mv);
            } else {
                nonmates += 1;
                searcher.heuristics.lock().history[history_index(position.side_to_move(), mv)] =
                    MAX_HISTORY as i16;
            }
        }
        assert!(nonmates >= min_nonmates);
        assert!(!mates.is_empty());
        let mut context = test_search_context(&searcher, None);
        order_moves(&position, &mut checks, Move::NONE, &context, 8);
        assert!(checks[..min_nonmates].iter().all(|mv| !mates.contains(mv)));
        let mut pv = PvLine::new();
        let draw_on_quiet_move = position.halfmove_clock() == 119;
        let expected = if draw_on_quiet_move {
            searcher.static_eval_pair(&mut position).1
        } else {
            MATE - 9
        };
        assert_eq!(
            qsearch(&mut position, &mut context, -INF, INF, 8, 1, &mut pv, false),
            expected
        );
        if draw_on_quiet_move {
            assert!(pv.is_empty());
        } else {
            assert!(mates.contains(&pv[0]));
        }
        assert!(context.quiet_checks_searched <= QSEARCH_MAX_QUIET_CHECKS);
        assert_eq!(position.to_fen(), fen);
    }

    #[test]
    fn main_picker_defers_losing_captures_without_losing_moves() {
        let searcher = Searcher::without_default_network();
        let mut position = Position::from_fen("4k4/9/9/9/4p4/9/9/prn6/2P6/R4K3 w - - 0 1").unwrap();
        let losing = position.parse_uci_move("a0a2").unwrap();
        let winning = position.parse_uci_move("c1c2").unwrap();
        let quiet = position.parse_uci_move("a0a1").unwrap();
        assert!(position.see_legal_capture(losing) < 0);
        let context = test_search_context(&searcher, None);
        let order = MoveOrderContext {
            side_to_move: position.side_to_move(),
            prev_piece: None,
            prev_to: None,
            prev2_piece: None,
            prev2_to: None,
            pawn_key: position.pawn_hash(),
            killers: [Move::NONE; 2],
            countermove: Move::NONE,
            ply: 1,
        };
        for tt_move in [Move::NONE, losing] {
            let mut picker = MainMovePicker::new(&mut position, tt_move, &context, &order, false);
            let mut picked = Vec::new();
            while let Some(entry) = picker.next(&mut position, &context, &order) {
                picked.push(entry.mv);
            }
            let index = |mv| {
                picked
                    .iter()
                    .position(|&candidate| candidate == mv)
                    .unwrap()
            };
            if tt_move.is_none() {
                assert!(index(winning) < index(quiet));
                assert!(index(quiet) < index(losing));
            } else {
                assert_eq!(picked[0], tt_move);
            }
            let mut expected = position.legal_moves();
            expected.sort_by_key(|mv| mv.raw());
            picked.sort_by_key(|mv| mv.raw());
            assert_eq!(picked, expected);
        }
    }

    #[test]
    fn singular_extension_is_reached_from_a_shallower_tt_entry() {
        let searcher = Searcher::without_default_network();
        let mut position = Position::from_fen("4k4/9/9/9/4p4/9/9/9/r8/R4K3 w - - 0 1").unwrap();
        let capture = position.parse_uci_move("a0a1").unwrap();
        searcher.tt_store(position.key(), 6, 1120, None, capture, Bound::Lower, 0);
        let mut context = test_search_context(&searcher, Some(200_000));
        let mut pv = PvLine::new();
        let _ = negamax(
            &mut position,
            &mut context,
            8,
            1119,
            1120,
            1,
            None,
            false,
            &mut pv,
        );
        assert!(!context.should_stop());
        assert!(context.singular_extensions > 0);
        assert_eq!(context.excluded_moves[1], Move::NONE);
        assert_eq!(pv.first(), Some(&capture));
    }

    #[test]
    fn singular_verification_stops_without_leaking_its_guard() {
        let searcher = Searcher::without_default_network();
        let mut position = Position::from_fen("4k4/9/9/9/4p4/9/9/9/r8/R4K3 w - - 0 1").unwrap();
        let before = position.to_fen();
        let capture = position.parse_uci_move("a0a1").unwrap();
        searcher.tt_store(position.key(), 6, 1120, None, capture, Bound::Lower, 0);
        let mut context = test_search_context(&searcher, Some(2));
        let mut pv = PvLine::new();
        let _ = negamax(
            &mut position,
            &mut context,
            8,
            1119,
            1120,
            1,
            None,
            false,
            &mut pv,
        );
        assert!(context.should_stop());
        assert_eq!(context.excluded_moves[1], Move::NONE);
        assert_eq!(position.to_fen(), before);
    }

    #[test]
    fn qsearch_wins_pawn_defended_by_pinned_knight() {
        let searcher = Searcher::without_default_network();
        let mut position =
            Position::from_fen("4k4/2pR5/c1b1n4/3P5/4R4/9/9/9/9/3K5 w - - 0 1").unwrap();
        let stand_pat = searcher.static_eval_pair(&mut position).1;
        let mut context = test_search_context(&searcher, None);
        let mut pv = PvLine::new();
        let score = qsearch(&mut position, &mut context, -INF, INF, 3, 0, &mut pv, false);
        assert_eq!(score, stand_pat + piece_value(PieceKind::Pawn));
        assert_eq!(pv.first().map(|mv| mv.uci()).as_deref(), Some("d8c8"));
    }

    #[test]
    fn qsearch_finds_quiet_mate_without_captures() {
        let searcher = Searcher::without_default_network();
        let mut position = Position::from_fen("4k4/3R1R3/2N6/9/4P4/9/9/9/9/4K4 w - - 0 1").unwrap();
        assert!(position.legal_captures().is_empty());
        let stand_pat = searcher.static_eval_pair(&mut position).1;
        let mut context = test_search_context(&searcher, None);
        let mut pv = PvLine::new();
        assert_eq!(
            qsearch(&mut position, &mut context, -INF, INF, 1, 0, &mut pv, false,),
            stand_pat,
        );

        let mut context = test_search_context(&searcher, None);
        assert_eq!(
            qsearch(&mut position, &mut context, -INF, INF, 1, 1, &mut pv, false,),
            MATE - 2,
        );
        assert!(matches!(pv[0].uci().as_str(), "d8e8" | "d8d9"));
        position.do_move(pv[0]).unwrap();
        assert!(position.is_in_check(position.side_to_move()));
        assert_eq!(position.game_result(), RepetitionResult::Lose);
    }

    #[test]
    fn qsearch_keeps_mating_capture_with_pinned_defender() {
        let searcher = Searcher::without_default_network();
        let mut position =
            Position::from_fen("3pk4/3R5/2N1n4/9/4Rp3/9/9/9/9/5K3 w - - 0 1").unwrap();
        let mate = position.parse_uci_move("d8d9").unwrap();
        // The knight on e7 cannot recapture without exposing its king.
        assert!(position.see_legal_capture(mate) >= 0);
        assert!(position.gives_check(mate));
        position.do_move(mate).unwrap();
        assert_eq!(position.game_result(), RepetitionResult::Lose);
        position.undo_move();

        let mut context = test_search_context(&searcher, None);
        let mut pv = PvLine::new();
        assert_eq!(
            qsearch(&mut position, &mut context, -INF, INF, 3, 0, &mut pv, false,),
            MATE - 4,
        );
        assert_eq!(pv.first(), Some(&mate));
    }

    #[test]
    fn qsearch_stops_after_a_capture_beta_cutoff() {
        let searcher = Searcher::without_default_network();
        let mut position =
            Position::from_fen("4k4/c2R1R3/2N6/9/4P4/9/9/9/9/4K4 w - - 0 1").unwrap();
        assert!(!position.generate_legal_quiet_checks_mut().is_empty());
        let stand_pat = searcher.static_eval_pair(&mut position).1;
        let mut context = test_search_context(&searcher, None);
        let mut pv = PvLine::new();
        // Keep ProbCut out of this window so the first capture alone suffices.
        assert_eq!(
            qsearch(
                &mut position,
                &mut context,
                stand_pat - 1,
                stand_pat + 200,
                1,
                1,
                &mut pv,
                false,
            ),
            MATE - 2,
        );
        assert_eq!(context.nodes, 2);
        assert_eq!(context.beta_cuts, 1);
        assert!(position.piece_at(pv[0].to()).is_some());
        assert!(matches!(
            searcher.tt_probe(position.key()).unwrap().bound,
            Bound::Lower
        ));
    }

    #[test]
    fn interrupted_probcut_fail_low_does_not_poison_later_qsearch() {
        let searcher = Searcher::without_default_network();
        let fen = "3k5/9/9/9/9/9/9/9/r8/R3K4 w - - 0 1";
        let mut position = Position::from_fen(fen).unwrap();
        let key = position.key();
        let mut context = test_search_context(&searcher, Some(2));
        let mut pv = PvLine::new();

        // Depth four enables ProbCut without IID. Disable null-move pruning
        // and stop in the capture's qsearch, before the main move loop runs.
        // Its neutral return fails the positive ProbCut threshold. Before
        // the stop guards, the main loop then stored -INF - ply as Upper.
        let score = negamax(
            &mut position,
            &mut context,
            4,
            -1,
            0,
            3,
            None,
            false,
            &mut pv,
        );
        assert!(context.should_stop());
        assert_eq!(context.qnodes, 1);
        assert!(pv.is_empty());
        assert_eq!(position.to_fen(), fen);
        assert_eq!(position.key(), key);
        let entry = searcher.tt_probe(key);

        // Reuse the TT with a fresh search budget at a different ply. A
        // poisoned Upper entry used to make this qsearch return -30002.
        let mut resumed_context = test_search_context(&searcher, None);
        let resumed_score = qsearch(
            &mut position,
            &mut resumed_context,
            -INF,
            INF,
            1,
            0,
            &mut pv,
            false,
        );
        assert!(
            entry.is_none(),
            "interrupted node stored {entry:?}; later qsearch returned {resumed_score}"
        );
        assert_eq!(score, 0);
        assert_eq!(resumed_score, piece_value(PieceKind::Rook));
    }

    #[test]
    fn interrupted_probcut_fail_high_does_not_store_lower_bound() {
        let fen = "3k5/9/9/9/9/9/9/9/r8/R3K4 w - - 0 1";
        for beta in [-200, -110] {
            // Stop either in the initial qsearch or in the confirmation
            // search. In both cases, 0 >= beta + 110 must not justify a
            // Lower entry for an interrupted node.
            for nodes in [2, 3] {
                let searcher = Searcher::without_default_network();
                let mut position = Position::from_fen(fen).unwrap();
                let key = position.key();
                let mut context = test_search_context(&searcher, Some(nodes));
                let mut pv = PvLine::new();
                let score = negamax(
                    &mut position,
                    &mut context,
                    4,
                    beta - 1,
                    beta,
                    3,
                    None,
                    false,
                    &mut pv,
                );

                assert!(context.should_stop(), "beta={beta} nodes={nodes}");
                assert_eq!(context.qnodes, 1);
                assert_eq!(score, 0);
                assert!(pv.is_empty());
                assert_eq!(position.to_fen(), fen);
                assert_eq!(position.key(), key);
                let entry = searcher.tt_probe(key);
                assert!(
                    entry.is_none(),
                    "beta={beta} nodes={nodes}: interrupted node stored {entry:?}"
                );
            }
        }
    }

    #[test]
    fn clock_budget_uses_moves_to_go_and_overhead() {
        let options = Options {
            move_overhead: Duration::from_millis(200),
            ..Options::default()
        };
        let limits = SearchLimits {
            white_time: Some(Duration::from_secs(30)),
            white_inc: Some(Duration::from_millis(500)),
            moves_to_go: Some(20),
            ..SearchLimits::default()
        };
        let budget = compute_search_budget(Color::White, &options, &limits);

        let soft = budget.soft_limit.expect("soft limit");
        let hard = budget.hard_limit.expect("hard limit");
        assert!(soft >= Duration::from_millis(900));
        assert!(hard >= soft);
        assert!(hard < Duration::from_secs(30));
    }

    #[test]
    fn infinite_search_disables_time_management() {
        let limits = SearchLimits {
            infinite: true,
            move_time: Some(Duration::from_secs(1)),
            ..SearchLimits::default()
        };
        let budget = compute_search_budget(Color::White, &Options::default(), &limits);

        assert!(budget.soft_limit.is_none());
        assert!(budget.hard_limit.is_none());
    }

    #[test]
    fn tt_score_round_trip_preserves_mate_distance() {
        for score in [MATE - 12, -MATE + 12] {
            let stored = value_to_tt_score(score, 5);
            let restored = tt_score_to_value(stored, 5);

            assert_eq!(restored, score);
        }
    }

    #[test]
    fn tt_mate_score_adjusts_when_probed_at_new_ply() {
        let stored_win = value_to_tt_score(MATE - 12, 5);
        let stored_loss = value_to_tt_score(-MATE + 12, 5);

        assert_eq!(tt_score_to_value(stored_win, 7), MATE - 14);
        assert_eq!(tt_score_to_value(stored_loss, 7), -MATE + 14);
    }

    #[test]
    fn tt_store_preserves_eval_for_same_key() {
        let tt = SharedTranspositionTable::new(1);
        let key = 42;
        tt.store(key, 1, 10, Some(123), Move::NONE, Bound::Upper, 1);
        tt.store(key, 2, 20, None, Move::NONE, Bound::Lower, 1);

        let entry = tt.probe(key).expect("tt entry");
        assert!(entry.has_eval);
        assert_eq!(entry.eval, 123);
        assert_eq!(entry.score, 20);
    }

    #[test]
    fn tt_store_does_not_replace_much_deeper_entry_with_shallow_exact() {
        let tt = SharedTranspositionTable::new(1);
        let key = 42;
        tt.store(key, 8, 80, None, Move::NONE, Bound::Lower, 1);
        tt.store(key, 5, 50, None, Move::NONE, Bound::Exact, 1);

        let entry = tt.probe(key).expect("tt entry");
        assert_eq!(entry.depth, 8);
        assert_eq!(entry.score, 80);
        assert!(matches!(entry.bound, Bound::Lower));
    }

    #[test]
    fn tt_store_replaces_near_depth_entry_with_exact() {
        let tt = SharedTranspositionTable::new(1);
        let key = 42;
        tt.store(key, 7, 70, None, Move::NONE, Bound::Lower, 1);
        tt.store(key, 5, 50, None, Move::NONE, Bound::Exact, 1);

        let entry = tt.probe(key).expect("tt entry");
        assert_eq!(entry.depth, 5);
        assert_eq!(entry.score, 50);
        assert!(matches!(entry.bound, Bound::Exact));
    }
}
