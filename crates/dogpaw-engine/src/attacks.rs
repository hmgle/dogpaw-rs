use std::sync::OnceLock;

use super::{Color, Piece, Square};
use crate::board::{BOARD_LEN, FILES};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct Bitboard {
    lo: u64,
    hi: u64,
}

impl Bitboard {
    const EMPTY: Self = Self { lo: 0, hi: 0 };
    const ONE: Self = Self { lo: 1, hi: 0 };

    const fn from_parts(hi: u64, lo: u64) -> Self {
        Self { lo, hi }
    }

    const fn from_u64(value: u64) -> Self {
        Self { lo: value, hi: 0 }
    }

    fn square(square: Square) -> Self {
        Self::ONE.shl(square.index() as u32)
    }

    #[inline(always)]
    pub(crate) fn from_square(square: Square) -> Self {
        Self::square(square)
    }

    #[inline(always)]
    pub(crate) fn as_u128(self) -> u128 {
        (u128::from(self.hi) << 64) | u128::from(self.lo)
    }

    #[inline(always)]
    pub(crate) fn from_u128(value: u128) -> Self {
        Self {
            lo: value as u64,
            hi: (value >> 64) as u64,
        }
    }

    #[inline(always)]
    pub(crate) const fn is_empty(self) -> bool {
        self.lo == 0 && self.hi == 0
    }

    #[inline(always)]
    pub(crate) const fn contains(self, square: Square) -> bool {
        let index = square.index();
        if index < 64 {
            (self.lo & (1_u64 << index)) != 0
        } else {
            (self.hi & (1_u64 << (index - 64))) != 0
        }
    }

    fn popcount(self) -> u32 {
        self.lo.count_ones() + self.hi.count_ones()
    }

    fn wrapping_sub(self, rhs: Self) -> Self {
        let (lo, borrow) = self.lo.overflowing_sub(rhs.lo);
        let hi = self.hi.wrapping_sub(rhs.hi).wrapping_sub(borrow as u64);
        Self { lo, hi }
    }

    fn wrapping_mul(self, rhs: Self) -> Self {
        let product = (self.lo as u128)
            .wrapping_mul(rhs.lo as u128)
            .wrapping_add((self.hi as u128).wrapping_mul(rhs.lo as u128) << 64)
            .wrapping_add((self.lo as u128).wrapping_mul(rhs.hi as u128) << 64);
        Self {
            lo: product as u64,
            hi: (product >> 64) as u64,
        }
    }

    fn shl(self, shift: u32) -> Self {
        match shift {
            0 => self,
            1..=63 => Self {
                lo: self.lo << shift,
                hi: (self.hi << shift) | (self.lo >> (64 - shift)),
            },
            64 => Self { lo: 0, hi: self.lo },
            65..=127 => Self {
                lo: 0,
                hi: self.lo << (shift - 64),
            },
            _ => Self::EMPTY,
        }
    }

    fn shr(self, shift: u32) -> Self {
        match shift {
            0 => self,
            1..=63 => Self {
                lo: (self.lo >> shift) | (self.hi << (64 - shift)),
                hi: self.hi >> shift,
            },
            64 => Self { lo: self.hi, hi: 0 },
            65..=127 => Self {
                lo: self.hi >> (shift - 64),
                hi: 0,
            },
            _ => Self::EMPTY,
        }
    }
}

impl std::ops::BitAnd for Bitboard {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self {
            lo: self.lo & rhs.lo,
            hi: self.hi & rhs.hi,
        }
    }
}

impl std::ops::BitOr for Bitboard {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self {
            lo: self.lo | rhs.lo,
            hi: self.hi | rhs.hi,
        }
    }
}

impl std::ops::BitXor for Bitboard {
    type Output = Self;

    fn bitxor(self, rhs: Self) -> Self::Output {
        Self {
            lo: self.lo ^ rhs.lo,
            hi: self.hi ^ rhs.hi,
        }
    }
}

impl std::ops::Not for Bitboard {
    type Output = Self;

    fn not(self) -> Self::Output {
        Self {
            lo: !self.lo,
            hi: !self.hi,
        }
    }
}

#[derive(Debug, Clone, Copy, Default)]
struct Magic {
    mask: Bitboard,
    magic: Bitboard,
    shift: u32,
    offset: usize,
}

impl Magic {
    #[inline(always)]
    fn index(self, occupied: Bitboard) -> usize {
        ((occupied & self.mask)
            .wrapping_mul(self.magic)
            .shr(self.shift)
            .lo) as usize
    }
}

#[derive(Debug)]
struct MagicTables {
    rook_magics: [Magic; BOARD_LEN],
    cannon_magics: [Magic; BOARD_LEN],
    bishop_magics: [Magic; BOARD_LEN],
    knight_magics: [Magic; BOARD_LEN],
    knight_to_magics: [Magic; BOARD_LEN],
    rook_table: Vec<Bitboard>,
    cannon_table: Vec<Bitboard>,
    bishop_table: Vec<Bitboard>,
    knight_table: Vec<Bitboard>,
    knight_to_table: Vec<Bitboard>,
    pseudo: [[Bitboard; BOARD_LEN]; PieceTypeMagic::COUNT],
    pawn_attacks: [[Bitboard; BOARD_LEN]; 2],
    pawn_attacks_to: [[Bitboard; BOARD_LEN]; 2],
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PieceTypeMagic {
    Rook = 0,
    Advisor = 1,
    Cannon = 2,
    Knight = 4,
    Bishop = 5,
    King = 6,
    KnightTo = 7,
}

impl PieceTypeMagic {
    const COUNT: usize = 8;
}

static TABLES: OnceLock<MagicTables> = OnceLock::new();

pub(crate) fn occupied_from_board(board: &[Option<Piece>; BOARD_LEN]) -> Bitboard {
    let mut occupied = Bitboard::EMPTY;
    for (index, piece) in board.iter().enumerate() {
        if piece.is_some() {
            occupied = occupied | Bitboard::square(Square::from_index(index as u8));
        }
    }
    occupied
}

#[inline(always)]
pub(crate) fn rook_attacks(square: Square, occupied: Bitboard) -> Bitboard {
    let tables = tables();
    magic_lookup(&tables.rook_magics, &tables.rook_table, square, occupied)
}

#[inline(always)]
pub(crate) fn cannon_attacks(square: Square, occupied: Bitboard) -> Bitboard {
    let tables = tables();
    magic_lookup(
        &tables.cannon_magics,
        &tables.cannon_table,
        square,
        occupied,
    )
}

#[inline(always)]
pub(crate) fn bishop_attacks(square: Square, occupied: Bitboard) -> Bitboard {
    let tables = tables();
    magic_lookup(
        &tables.bishop_magics,
        &tables.bishop_table,
        square,
        occupied,
    )
}

#[inline(always)]
pub(crate) fn knight_attacks(square: Square, occupied: Bitboard) -> Bitboard {
    let tables = tables();
    magic_lookup(
        &tables.knight_magics,
        &tables.knight_table,
        square,
        occupied,
    )
}

#[inline(always)]
pub(crate) fn knight_to_attacks(square: Square, occupied: Bitboard) -> Bitboard {
    let tables = tables();
    magic_lookup(
        &tables.knight_to_magics,
        &tables.knight_to_table,
        square,
        occupied,
    )
}

#[inline(always)]
pub(crate) fn rook_pseudo_attacks(square: Square) -> Bitboard {
    tables().pseudo[PieceTypeMagic::Rook as usize][square.index()]
}

#[inline(always)]
pub(crate) fn bishop_pseudo_attacks(square: Square) -> Bitboard {
    tables().pseudo[PieceTypeMagic::Bishop as usize][square.index()]
}

#[inline(always)]
pub(crate) fn knight_pseudo_attacks(square: Square) -> Bitboard {
    tables().pseudo[PieceTypeMagic::Knight as usize][square.index()]
}

#[inline(always)]
pub(crate) fn knight_to_leg_mask(square: Square) -> Bitboard {
    tables().knight_to_magics[square.index()].mask
}

#[inline(always)]
pub(crate) fn king_attacks(square: Square) -> Bitboard {
    tables().pseudo[PieceTypeMagic::King as usize][square.index()]
}

#[inline(always)]
pub(crate) fn advisor_attacks(square: Square) -> Bitboard {
    tables().pseudo[PieceTypeMagic::Advisor as usize][square.index()]
}

#[inline(always)]
pub(crate) fn pawn_attacks(color: Color, square: Square) -> Bitboard {
    tables().pawn_attacks[color.index()][square.index()]
}

#[inline(always)]
pub(crate) fn pawn_attacks_to(color: Color, square: Square) -> Bitboard {
    tables().pawn_attacks_to[color.index()][square.index()]
}

pub(crate) fn warmup() {
    let _ = tables();
}

#[inline(always)]
fn tables() -> &'static MagicTables {
    TABLES.get_or_init(MagicTables::new)
}

impl MagicTables {
    fn new() -> Self {
        let mut tables = Self {
            rook_magics: [Magic::default(); BOARD_LEN],
            cannon_magics: [Magic::default(); BOARD_LEN],
            bishop_magics: [Magic::default(); BOARD_LEN],
            knight_magics: [Magic::default(); BOARD_LEN],
            knight_to_magics: [Magic::default(); BOARD_LEN],
            rook_table: Vec::with_capacity(0x108000),
            cannon_table: Vec::with_capacity(0x108000),
            bishop_table: Vec::with_capacity(0x228),
            knight_table: Vec::with_capacity(0x380),
            knight_to_table: Vec::with_capacity(0x3E0),
            pseudo: [[Bitboard::EMPTY; BOARD_LEN]; PieceTypeMagic::COUNT],
            pawn_attacks: [[Bitboard::EMPTY; BOARD_LEN]; 2],
            pawn_attacks_to: [[Bitboard::EMPTY; BOARD_LEN]; 2],
        };
        init_magics(
            PieceTypeMagic::Rook,
            &mut tables.rook_table,
            &mut tables.rook_magics,
            &ROOK_MAGICS_INIT,
            None,
        );
        let rook_masks: [Bitboard; BOARD_LEN] = tables.rook_magics.map(|magic| magic.mask);
        init_magics(
            PieceTypeMagic::Cannon,
            &mut tables.cannon_table,
            &mut tables.cannon_magics,
            &ROOK_MAGICS_INIT,
            Some(&rook_masks),
        );
        init_magics(
            PieceTypeMagic::Bishop,
            &mut tables.bishop_table,
            &mut tables.bishop_magics,
            &BISHOP_MAGICS_INIT,
            None,
        );
        init_magics(
            PieceTypeMagic::Knight,
            &mut tables.knight_table,
            &mut tables.knight_magics,
            &KNIGHT_MAGICS_INIT,
            None,
        );
        init_magics(
            PieceTypeMagic::KnightTo,
            &mut tables.knight_to_table,
            &mut tables.knight_to_magics,
            &KNIGHT_TO_MAGICS_INIT,
            None,
        );

        for index in 0..BOARD_LEN {
            let square = Square::from_index(index as u8);
            tables.pawn_attacks[Color::White.index()][index] = pawn_attack_bb(Color::White, square);
            tables.pawn_attacks[Color::Black.index()][index] = pawn_attack_bb(Color::Black, square);
            tables.pawn_attacks_to[Color::White.index()][index] =
                pawn_attacks_to_bb(Color::White, square);
            tables.pawn_attacks_to[Color::Black.index()][index] =
                pawn_attacks_to_bb(Color::Black, square);
            tables.pseudo[PieceTypeMagic::Rook as usize][index] = magic_lookup(
                &tables.rook_magics,
                &tables.rook_table,
                square,
                Bitboard::EMPTY,
            );
            tables.pseudo[PieceTypeMagic::Bishop as usize][index] = magic_lookup(
                &tables.bishop_magics,
                &tables.bishop_table,
                square,
                Bitboard::EMPTY,
            );
            tables.pseudo[PieceTypeMagic::Knight as usize][index] = magic_lookup(
                &tables.knight_magics,
                &tables.knight_table,
                square,
                Bitboard::EMPTY,
            );

            if palace().contains(square) {
                for direction in [NORTH, SOUTH, WEST, EAST] {
                    tables.pseudo[PieceTypeMagic::King as usize][index] = tables.pseudo
                        [PieceTypeMagic::King as usize][index]
                        | safe_destination(square, direction);
                }
                tables.pseudo[PieceTypeMagic::King as usize][index] =
                    tables.pseudo[PieceTypeMagic::King as usize][index] & palace();
                for direction in [NORTH_WEST, NORTH_EAST, SOUTH_WEST, SOUTH_EAST] {
                    tables.pseudo[PieceTypeMagic::Advisor as usize][index] = tables.pseudo
                        [PieceTypeMagic::Advisor as usize][index]
                        | safe_destination(square, direction);
                }
                tables.pseudo[PieceTypeMagic::Advisor as usize][index] =
                    tables.pseudo[PieceTypeMagic::Advisor as usize][index] & palace();
            }
        }
        tables
    }
}

fn init_magics(
    piece: PieceTypeMagic,
    table: &mut Vec<Bitboard>,
    magics: &mut [Magic; BOARD_LEN],
    magics_init: &[Bitboard; BOARD_LEN],
    masks: Option<&[Bitboard; BOARD_LEN]>,
) {
    for square_index in 0..BOARD_LEN {
        let square = Square::from_index(square_index as u8);
        let edges = ((rank_bb(0) | rank_bb(9)) & !rank_bb(square.rank()))
            | ((file_bb(0) | file_bb(8)) & !file_bb(square.file()));
        let mask = match (piece, masks) {
            (PieceTypeMagic::Rook, _) => sliding_attack(square, Bitboard::EMPTY, piece),
            (PieceTypeMagic::Cannon, Some(masks)) => masks[square_index],
            (PieceTypeMagic::Bishop | PieceTypeMagic::Knight | PieceTypeMagic::KnightTo, _) => {
                lame_leaper_path(piece, square)
            }
            _ => unreachable!("invalid magic initializer"),
        };
        let mask = if piece == PieceTypeMagic::KnightTo {
            mask
        } else {
            mask & !edges
        };
        let shift = 128 - mask.popcount();
        let offset = table.len();
        magics[square_index] = Magic {
            mask,
            magic: magics_init[square_index],
            shift,
            offset,
        };

        let mut occupied = Bitboard::EMPTY;
        loop {
            let attack = match piece {
                PieceTypeMagic::Rook | PieceTypeMagic::Cannon => {
                    sliding_attack(square, occupied, piece)
                }
                PieceTypeMagic::Bishop | PieceTypeMagic::Knight | PieceTypeMagic::KnightTo => {
                    lame_leaper_attack(piece, square, occupied)
                }
                _ => unreachable!("invalid magic attack initializer"),
            };
            let table_index = offset + magics[square_index].index(occupied);
            if table_index >= table.len() {
                table.resize(table_index + 1, Bitboard::EMPTY);
            }
            table[table_index] = attack;
            occupied = occupied.wrapping_sub(mask) & mask;
            if occupied.is_empty() {
                break;
            }
        }
    }
}

#[inline(always)]
fn magic_lookup(
    magics: &[Magic; BOARD_LEN],
    table: &[Bitboard],
    square: Square,
    occupied: Bitboard,
) -> Bitboard {
    let magic = magics[square.index()];
    table[magic.offset + magic.index(occupied)]
}

fn sliding_attack(square: Square, occupied: Bitboard, piece: PieceTypeMagic) -> Bitboard {
    let mut attack = Bitboard::EMPTY;
    for direction in [NORTH, SOUTH, EAST, WEST] {
        let mut hurdle = false;
        let mut current = square.index() as i8 + direction;
        let mut previous = square;
        while let Some(to) = square_from_signed(current) {
            if distance(previous, to) != 1 {
                break;
            }
            if piece == PieceTypeMagic::Rook || hurdle {
                attack = attack | Bitboard::square(to);
            }
            if occupied.contains(to) {
                if piece == PieceTypeMagic::Cannon && !hurdle {
                    hurdle = true;
                } else {
                    break;
                }
            }
            previous = to;
            current += direction;
        }
    }
    attack
}

fn safe_destination(square: Square, direction: i8) -> Bitboard {
    let Some(to) = square_from_signed(square.index() as i8 + direction) else {
        return Bitboard::EMPTY;
    };
    if distance(square, to) <= 2 {
        Bitboard::square(to)
    } else {
        Bitboard::EMPTY
    }
}

fn lame_leaper_path_with_direction(
    piece: PieceTypeMagic,
    mut square: Square,
    mut direction: i8,
) -> Bitboard {
    let Some(mut to) = square_from_signed(square.index() as i8 + direction) else {
        return Bitboard::EMPTY;
    };
    if distance(square, to) >= 4 {
        return Bitboard::EMPTY;
    }
    if piece == PieceTypeMagic::KnightTo {
        std::mem::swap(&mut square, &mut to);
        direction = -direction;
    }

    let rank_step = if direction > 0 { NORTH } else { SOUTH };
    let file_step = if to.file() > square.file() {
        EAST
    } else {
        WEST
    };
    let diff = (to.file() - square.file()).abs() - (to.rank() - square.rank()).abs();
    let path_index = if diff > 0 {
        square.index() as i8 + file_step
    } else if diff < 0 {
        square.index() as i8 + rank_step
    } else {
        square.index() as i8 + file_step + rank_step
    };
    square_from_signed(path_index)
        .map(Bitboard::square)
        .unwrap_or(Bitboard::EMPTY)
}

fn lame_leaper_path(piece: PieceTypeMagic, square: Square) -> Bitboard {
    let mut path = Bitboard::EMPTY;
    for &direction in leaper_directions(piece) {
        path = path | lame_leaper_path_with_direction(piece, square, direction);
    }
    if piece == PieceTypeMagic::Bishop {
        path & half_board(square)
    } else {
        path
    }
}

fn lame_leaper_attack(piece: PieceTypeMagic, square: Square, occupied: Bitboard) -> Bitboard {
    let mut attack = Bitboard::EMPTY;
    for &direction in leaper_directions(piece) {
        let Some(to) = square_from_signed(square.index() as i8 + direction) else {
            continue;
        };
        if distance(square, to) < 4
            && (occupied & lame_leaper_path_with_direction(piece, square, direction)).is_empty()
        {
            attack = attack | Bitboard::square(to);
        }
    }
    if piece == PieceTypeMagic::Bishop {
        attack & half_board(square)
    } else {
        attack
    }
}

fn leaper_directions(piece: PieceTypeMagic) -> &'static [i8] {
    const BISHOP: [i8; 4] = [
        2 * NORTH_EAST,
        2 * SOUTH_EAST,
        2 * SOUTH_WEST,
        2 * NORTH_WEST,
    ];
    const KNIGHT: [i8; 8] = [
        2 * SOUTH + WEST,
        2 * SOUTH + EAST,
        SOUTH + 2 * WEST,
        SOUTH + 2 * EAST,
        NORTH + 2 * WEST,
        NORTH + 2 * EAST,
        2 * NORTH + WEST,
        2 * NORTH + EAST,
    ];
    if piece == PieceTypeMagic::Bishop {
        &BISHOP
    } else {
        &KNIGHT
    }
}

fn pawn_attack_bb(color: Color, square: Square) -> Bitboard {
    let mut attack = if color == Color::White {
        shift(NORTH, Bitboard::square(square))
    } else {
        shift(SOUTH, Bitboard::square(square))
    };
    if square.crossed_river(color) {
        let source = Bitboard::square(square);
        attack = attack | shift(WEST, source) | shift(EAST, source);
    }
    attack
}

fn pawn_attacks_to_bb(color: Color, square: Square) -> Bitboard {
    let mut attack = if color == Color::White {
        shift(SOUTH, Bitboard::square(square))
    } else {
        shift(NORTH, Bitboard::square(square))
    };
    if square.crossed_river(color) {
        let source = Bitboard::square(square);
        attack = attack | shift(WEST, source) | shift(EAST, source);
    }
    attack
}

fn shift(direction: i8, board: Bitboard) -> Bitboard {
    match direction {
        NORTH => (board & !rank_bb(9)).shl(NORTH as u32),
        SOUTH => board.shr(NORTH as u32),
        EAST => (board & !file_bb(8)).shl(EAST as u32),
        WEST => (board & !file_bb(0)).shr(EAST as u32),
        _ => Bitboard::EMPTY,
    }
}

fn palace() -> Bitboard {
    Bitboard::from_parts(0x000000000070381C, 0x0000000000E07038)
}

fn half_board(square: Square) -> Bitboard {
    if square.rank() > 4 {
        rank_bb(5) | rank_bb(6) | rank_bb(7) | rank_bb(8) | rank_bb(9)
    } else {
        rank_bb(0) | rank_bb(1) | rank_bb(2) | rank_bb(3) | rank_bb(4)
    }
}

fn rank_bb(rank: i8) -> Bitboard {
    Bitboard::from_u64(0x1FF).shl(FILES as u32 * rank as u32)
}

fn file_bb(file: i8) -> Bitboard {
    Bitboard::from_parts(0x0000000000020100, 0x8040201008040201).shl(file as u32)
}

fn square_from_signed(index: i8) -> Option<Square> {
    if (0..BOARD_LEN as i8).contains(&index) {
        Some(Square::from_index(index as u8))
    } else {
        None
    }
}

fn distance(from: Square, to: Square) -> i8 {
    (from.file() - to.file())
        .abs()
        .max((from.rank() - to.rank()).abs())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn magics_are_collision_safe() {
        for square_index in 0..BOARD_LEN {
            let square = Square::from_index(square_index as u8);
            let rook_mask = magic_mask(PieceTypeMagic::Rook, square);
            assert_magic_has_no_destructive_collisions(
                PieceTypeMagic::Rook,
                square,
                rook_mask,
                ROOK_MAGICS_INIT[square_index],
            );
            assert_magic_has_no_destructive_collisions(
                PieceTypeMagic::Cannon,
                square,
                rook_mask,
                ROOK_MAGICS_INIT[square_index],
            );
            assert_magic_has_no_destructive_collisions(
                PieceTypeMagic::Bishop,
                square,
                magic_mask(PieceTypeMagic::Bishop, square),
                BISHOP_MAGICS_INIT[square_index],
            );
            assert_magic_has_no_destructive_collisions(
                PieceTypeMagic::Knight,
                square,
                magic_mask(PieceTypeMagic::Knight, square),
                KNIGHT_MAGICS_INIT[square_index],
            );
            assert_magic_has_no_destructive_collisions(
                PieceTypeMagic::KnightTo,
                square,
                magic_mask(PieceTypeMagic::KnightTo, square),
                KNIGHT_TO_MAGICS_INIT[square_index],
            );
        }
    }

    fn magic_mask(piece: PieceTypeMagic, square: Square) -> Bitboard {
        let edges = ((rank_bb(0) | rank_bb(9)) & !rank_bb(square.rank()))
            | ((file_bb(0) | file_bb(8)) & !file_bb(square.file()));
        let mask = match piece {
            PieceTypeMagic::Rook | PieceTypeMagic::Cannon => {
                sliding_attack(square, Bitboard::EMPTY, PieceTypeMagic::Rook)
            }
            PieceTypeMagic::Bishop | PieceTypeMagic::Knight | PieceTypeMagic::KnightTo => {
                lame_leaper_path(piece, square)
            }
            _ => unreachable!("piece is not magic-backed"),
        };
        if piece == PieceTypeMagic::KnightTo {
            mask
        } else {
            mask & !edges
        }
    }

    fn assert_magic_has_no_destructive_collisions(
        piece: PieceTypeMagic,
        square: Square,
        mask: Bitboard,
        magic_value: Bitboard,
    ) {
        let magic = Magic {
            mask,
            magic: magic_value,
            shift: 128 - mask.popcount(),
            offset: 0,
        };
        let mut table = vec![None; 1_usize << mask.popcount()];
        let mut occupied = Bitboard::EMPTY;
        loop {
            let attack = match piece {
                PieceTypeMagic::Rook | PieceTypeMagic::Cannon => {
                    sliding_attack(square, occupied, piece)
                }
                PieceTypeMagic::Bishop | PieceTypeMagic::Knight | PieceTypeMagic::KnightTo => {
                    lame_leaper_attack(piece, square, occupied)
                }
                _ => unreachable!("piece is not magic-backed"),
            };
            let index = magic.index(occupied);
            match table[index] {
                Some(previous) => assert_eq!(
                    previous,
                    attack,
                    "{piece:?} magic collision on square {square_index}",
                    square_index = square.index(),
                ),
                None => table[index] = Some(attack),
            }
            occupied = occupied.wrapping_sub(mask) & mask;
            if occupied.is_empty() {
                break;
            }
        }
    }
}

const NORTH: i8 = FILES;
const EAST: i8 = 1;
const SOUTH: i8 = -NORTH;
const WEST: i8 = -EAST;
const NORTH_EAST: i8 = NORTH + EAST;
const SOUTH_EAST: i8 = SOUTH + EAST;
const SOUTH_WEST: i8 = SOUTH + WEST;
const NORTH_WEST: i8 = NORTH + WEST;

const ROOK_MAGICS_INIT: [Bitboard; BOARD_LEN] = [
    Bitboard::from_parts(0x4040000404000A40, 0x8A08C0014C100400),
    Bitboard::from_parts(0x0420004802000020, 0x2000030408010808),
    Bitboard::from_parts(0x7040010400065040, 0x0018400000034301),
    Bitboard::from_parts(0x430000880A100040, 0x40084200E4040104),
    Bitboard::from_parts(0x0400200200C00100, 0x40080001000200A8),
    Bitboard::from_parts(0x4040010001200049, 0x000980880A840100),
    Bitboard::from_parts(0x064002A0C000410B, 0x000500010A200400),
    Bitboard::from_parts(0x0200000900042084, 0x0804810000064000),
    Bitboard::from_parts(0x8080010400860A02, 0x0000088000400131),
    Bitboard::from_parts(0x50002000085A0000, 0x21483041002041DA),
    Bitboard::from_parts(0x028A500052000064, 0x8010000120101204),
    Bitboard::from_parts(0x4000400110002040, 0x80200022B0000210),
    Bitboard::from_parts(0x0440400105000080, 0x0900010040080080),
    Bitboard::from_parts(0x00BA800080818008, 0x5200500401800200),
    Bitboard::from_parts(0x0010800200084010, 0x0401000800080080),
    Bitboard::from_parts(0x1A4080009024A104, 0x000805000C000002),
    Bitboard::from_parts(0x0300400440900010, 0x818280000822A200),
    Bitboard::from_parts(0x0C30800005200900, 0x460480A042200120),
    Bitboard::from_parts(0x002060100004C392, 0x80007840C00C0300),
    Bitboard::from_parts(0x8220009400204000, 0x2000102800008002),
    Bitboard::from_parts(0x0A18002400004000, 0x0800900000004200),
    Bitboard::from_parts(0x2008201000302020, 0x0010000114A50000),
    Bitboard::from_parts(0x008C001000240020, 0x4204000012008200),
    Bitboard::from_parts(0x0001020008008010, 0x0440100426208020),
    Bitboard::from_parts(0x1080010004108002, 0x1002100000080000),
    Bitboard::from_parts(0xE000808000020214, 0x0914040403015061),
    Bitboard::from_parts(0x6008004000048A18, 0x4242004008010228),
    Bitboard::from_parts(0xA830100008000480, 0x5C30400000010022),
    Bitboard::from_parts(0x000802080C000180, 0x0810000000004440),
    Bitboard::from_parts(0x0A91680010002160, 0x8010800920000040),
    Bitboard::from_parts(0xA011020008002040, 0x0082400A40020401),
    Bitboard::from_parts(0x50000400B0004000, 0x0901801002000000),
    Bitboard::from_parts(0x0800900100040008, 0x2020020A00010021),
    Bitboard::from_parts(0x0000600008000800, 0x011A00004A020081),
    Bitboard::from_parts(0x2002886040001220, 0x1044048420402120),
    Bitboard::from_parts(0x2011008020002101, 0x0900080840008100),
    Bitboard::from_parts(0x1101A42508040004, 0x40400000000000A4),
    Bitboard::from_parts(0x2400040084220000, 0x4000042080400008),
    Bitboard::from_parts(0x0280200080940040, 0x0020002000041430),
    Bitboard::from_parts(0x2018000050080010, 0x4008080020808008),
    Bitboard::from_parts(0x000CA90000240004, 0x1000400840184000),
    Bitboard::from_parts(0x0880100400800200, 0x0802080084828106),
    Bitboard::from_parts(0x0060400481080021, 0x0400118208101490),
    Bitboard::from_parts(0x0000002006200004, 0x0800440248300881),
    Bitboard::from_parts(0x2A10040440300009, 0x010020050029150A),
    Bitboard::from_parts(0x0E02A42800170200, 0x1080000000010A20),
    Bitboard::from_parts(0x8098040004004B00, 0x0420000082128105),
    Bitboard::from_parts(0x2008200142000200, 0x0810004001820C00),
    Bitboard::from_parts(0x420120020004A200, 0x0448004200020403),
    Bitboard::from_parts(0x0108800301A01800, 0x1820080200870042),
    Bitboard::from_parts(0x018E800081016800, 0x0922140050100A01),
    Bitboard::from_parts(0x0101200040000200, 0x02000040008412A0),
    Bitboard::from_parts(0x0000200020000200, 0x010000100D104040),
    Bitboard::from_parts(0x0240400002C28400, 0x0040408008400170),
    Bitboard::from_parts(0x0000200800008021, 0x00001008420C1000),
    Bitboard::from_parts(0x8020003100028004, 0x4000900100001C02),
    Bitboard::from_parts(0x0008001080004000, 0x40001000400400C0),
    Bitboard::from_parts(0x004A020008008001, 0x0002120004400A02),
    Bitboard::from_parts(0x0200800200C01004, 0x0008100020014001),
    Bitboard::from_parts(0x0002800200204004, 0x0004006044000800),
    Bitboard::from_parts(0x2103200040000401, 0x0001000000808440),
    Bitboard::from_parts(0x09200810A0408408, 0x0002240400261004),
    Bitboard::from_parts(0x510401124AA00304, 0x000080200A180001),
    Bitboard::from_parts(0x0122080208004100, 0x0880004090008080),
    Bitboard::from_parts(0x0811080001000301, 0x10C0020084001001),
    Bitboard::from_parts(0x0100040084040084, 0x0200040010800A20),
    Bitboard::from_parts(0x001A400A000500A0, 0x3500022D10085010),
    Bitboard::from_parts(0x5006850000140020, 0x0080010408102004),
    Bitboard::from_parts(0x6000200040002000, 0x2280024982004800),
    Bitboard::from_parts(0x4620400020041000, 0x8100020000001000),
    Bitboard::from_parts(0x000026004C410429, 0x0400058000400040),
    Bitboard::from_parts(0x00004110041804A2, 0x2600010000082884),
    Bitboard::from_parts(0x81001A0204100A02, 0x0521000004006000),
    Bitboard::from_parts(0x000428000C0000A0, 0x6002600318000000),
    Bitboard::from_parts(0x0000780020840018, 0x6000400000441008),
    Bitboard::from_parts(0x0210812012001020, 0x20008000CA100080),
    Bitboard::from_parts(0x6822020000102000, 0x8480400048040100),
    Bitboard::from_parts(0x101C800041002000, 0x10010010C4008081),
    Bitboard::from_parts(0x0000400240012013, 0x0A0C800040003001),
    Bitboard::from_parts(0x48080204A0022011, 0x1102000000800800),
    Bitboard::from_parts(0x0108000810043000, 0x2021000000880042),
    Bitboard::from_parts(0x9001846002002200, 0x0008A04000200202),
    Bitboard::from_parts(0x0840100008042260, 0x4002882000040000),
    Bitboard::from_parts(0x0430C22042410001, 0x0010002000004BC0),
    Bitboard::from_parts(0x44110C8281000201, 0x8208002000000208),
    Bitboard::from_parts(0x4000800034408080, 0x04280080002084F0),
    Bitboard::from_parts(0x0080E00010400004, 0x040000200004A022),
    Bitboard::from_parts(0x0040400040000970, 0x0204414000000408),
    Bitboard::from_parts(0x1000104500402202, 0x1043010000048108),
    Bitboard::from_parts(0x231A200001280000, 0x8608B02000084008),
];

const BISHOP_MAGICS_INIT: [Bitboard; BOARD_LEN] = [
    Bitboard::from_parts(0x00376C0000480001, 0x0880010041200801),
    Bitboard::from_parts(0x0017E60100000000, 0x0001000000000000),
    Bitboard::from_parts(0x0419840C00040030, 0x0000480288204041),
    Bitboard::from_parts(0x0013100000100202, 0x40000004000001A0),
    Bitboard::from_parts(0x2109904100320000, 0x2808002002A00120),
    Bitboard::from_parts(0x0203240002068000, 0x4001D10108800100),
    Bitboard::from_parts(0x0001964090001018, 0x7002040140001205),
    Bitboard::from_parts(0x0225F91800201080, 0x000304120101C208),
    Bitboard::from_parts(0x0900AF8102030000, 0x0680000002000388),
    Bitboard::from_parts(0x000017B128894000, 0x2104028200050000),
    Bitboard::from_parts(0x20800F9804080100, 0x1004A80011030002),
    Bitboard::from_parts(0x0460332208000040, 0x040E04410001200A),
    Bitboard::from_parts(0x8000492C20003028, 0x0004004044000800),
    Bitboard::from_parts(0x100004C540000000, 0x00402042000014C0),
    Bitboard::from_parts(0x5102466642401000, 0xA000100020240664),
    Bitboard::from_parts(0x0200012980701000, 0x08C0004014000020),
    Bitboard::from_parts(0x004400FE80004818, 0x8203008000801404),
    Bitboard::from_parts(0x5420006BC5086000, 0x6010000000202085),
    Bitboard::from_parts(0x00214004A9000100, 0x1400004008002E81),
    Bitboard::from_parts(0x0010600325200200, 0x0120802000144002),
    Bitboard::from_parts(0x94080C0120000480, 0x2044412212002000),
    Bitboard::from_parts(0x6448800110400100, 0x0000000000506400),
    Bitboard::from_parts(0x000100008A041200, 0x11101401500C1090),
    Bitboard::from_parts(0x4280910041000000, 0x60002410002000C0),
    Bitboard::from_parts(0x08C0489120024214, 0x0008414880202291),
    Bitboard::from_parts(0x2080B40050544300, 0x0426A04000000002),
    Bitboard::from_parts(0x8001938019090445, 0x040061000C000104),
    Bitboard::from_parts(0x00103048126E2283, 0x000002008420C3B0),
    Bitboard::from_parts(0x0200070100368420, 0x0800040208040002),
    Bitboard::from_parts(0x8000030808040800, 0x0A00128000001000),
    Bitboard::from_parts(0x0125028100114080, 0x5010280481100082),
    Bitboard::from_parts(0x0121028100114080, 0x5010280481120082),
    Bitboard::from_parts(0x0125028100114080, 0x5010280481100082),
    Bitboard::from_parts(0x4024004101028240, 0x0004A20000500060),
    Bitboard::from_parts(0x410802C8710C8812, 0x1001812000130814),
    Bitboard::from_parts(0x42100025E1058000, 0x0020440120000018),
    Bitboard::from_parts(0x0418008ED8000822, 0x44420400820000F0),
    Bitboard::from_parts(0x0000030778300000, 0x21008014040A8000),
    Bitboard::from_parts(0x0024800990805240, 0x00040200080C0040),
    Bitboard::from_parts(0x1080010B0C800008, 0x1840401040602208),
    Bitboard::from_parts(0xC202408A6460000C, 0x0809031120000800),
    Bitboard::from_parts(0x00901110C9040000, 0x0000000240A00001),
    Bitboard::from_parts(0xC202408A6460000C, 0x0809031500000800),
    Bitboard::from_parts(0x010020416EC20018, 0xC003400040040410),
    Bitboard::from_parts(0x081000003F200160, 0x6010C03040000008),
    Bitboard::from_parts(0x0120429000C081E7, 0x0000804200001812),
    Bitboard::from_parts(0x20020222000000B7, 0xB011000402201000),
    Bitboard::from_parts(0x0008061084112165, 0x8880040000418026),
    Bitboard::from_parts(0x0008061084112165, 0x8880040002458026),
    Bitboard::from_parts(0x0100600000882031, 0x8000004280810001),
    Bitboard::from_parts(0x0008061084112165, 0x8880840002418026),
    Bitboard::from_parts(0x0006000205000216, 0x60140044010001A8),
    Bitboard::from_parts(0x000001804020080D, 0xD80008400012001C),
    Bitboard::from_parts(0x2480000804001007, 0xE8108020001000F4),
    Bitboard::from_parts(0x440C400000015800, 0xA9CC00150B080410),
    Bitboard::from_parts(0x440C400000015880, 0xA9CC00150A080410),
    Bitboard::from_parts(0x1540008800400400, 0x6200082840020120),
    Bitboard::from_parts(0x0800008000300482, 0x9203008100100013),
    Bitboard::from_parts(0x0800000000300482, 0x9203008100100113),
    Bitboard::from_parts(0x0800000000300482, 0x9203008100100012),
    Bitboard::from_parts(0x0800000000300483, 0x9203008100100013),
    Bitboard::from_parts(0x8410020041102F08, 0x0422000208C08000),
    Bitboard::from_parts(0x0100000010090058, 0x0388011061000102),
    Bitboard::from_parts(0x0010014401010108, 0x0034444800000000),
    Bitboard::from_parts(0x1000484021008050, 0x8829480490100020),
    Bitboard::from_parts(0x0800704010804062, 0x4810A00000020000),
    Bitboard::from_parts(0xC00A814014000512, 0x0208402410204220),
    Bitboard::from_parts(0x2082000900000108, 0x0024500444001600),
    Bitboard::from_parts(0x8040002100409004, 0x8002110011010809),
    Bitboard::from_parts(0x000C200005410002, 0x1004404604480000),
    Bitboard::from_parts(0x3020084020120848, 0x0801782844520004),
    Bitboard::from_parts(0xB080420104000512, 0x2901310038803052),
    Bitboard::from_parts(0x008A408108080000, 0xF692816040001287),
    Bitboard::from_parts(0x0C13000800008008, 0x7D40000485880010),
    Bitboard::from_parts(0x0008020031500100, 0xE588D01000044100),
    Bitboard::from_parts(0x0010028910002039, 0x3320018000410404),
    Bitboard::from_parts(0x0008020431500100, 0xE588D01000044000),
    Bitboard::from_parts(0x0010028910042039, 0x3320018000450404),
    Bitboard::from_parts(0x2000000400000000, 0x894C002004240108),
    Bitboard::from_parts(0x8900400021200040, 0x157E000202900082),
    Bitboard::from_parts(0x40028212A0028210, 0x03F2004810100800),
    Bitboard::from_parts(0x0000010000020010, 0x00EEC00000820220),
    Bitboard::from_parts(0x800400A23C070820, 0x112FB98050021000),
    Bitboard::from_parts(0x0108084604040081, 0x4032402000500400),
    Bitboard::from_parts(0x020000040018A404, 0x2126413010200014),
    Bitboard::from_parts(0x0000090018000004, 0x400C58201000A800),
    Bitboard::from_parts(0x0000102200440200, 0x00C65940000C4002),
    Bitboard::from_parts(0xD018511020008110, 0x2103130220180000),
    Bitboard::from_parts(0x0224200000201080, 0x2403CE4013013004),
    Bitboard::from_parts(0x1800002048040400, 0x00015F8040A04004),
];

const KNIGHT_MAGICS_INIT: [Bitboard; BOARD_LEN] = [
    Bitboard::from_parts(0x61CC000000010400, 0x4201008902036000),
    Bitboard::from_parts(0x1C22500000108020, 0x0004800000810008),
    Bitboard::from_parts(0x1308200880800080, 0x00144080A0092024),
    Bitboard::from_parts(0x1308200880C00080, 0x00104080A0092024),
    Bitboard::from_parts(0xA462006100000008, 0x50140140000080D2),
    Bitboard::from_parts(0x8231008011002000, 0x40CA0820C00A9010),
    Bitboard::from_parts(0x012A800008080908, 0x1020810002000202),
    Bitboard::from_parts(0x0520B30201043000, 0x0000000021281070),
    Bitboard::from_parts(0x08B9458428840314, 0x1000142420881020),
    Bitboard::from_parts(0xA8142A8014000005, 0x1808000050040008),
    Bitboard::from_parts(0x520B1482010A0600, 0x00C1101008800080),
    Bitboard::from_parts(0x0009840100002040, 0x8018809400414400),
    Bitboard::from_parts(0x0009840110000040, 0x8018809400414400),
    Bitboard::from_parts(0x1202054810000110, 0x800E0010001C0000),
    Bitboard::from_parts(0x0101128860010001, 0x2000306000002880),
    Bitboard::from_parts(0xC800814620442401, 0x2040009400000004),
    Bitboard::from_parts(0x0020C24700003021, 0x010000112012490C),
    Bitboard::from_parts(0x8000492C20003000, 0x0004004044000800),
    Bitboard::from_parts(0x40405B8421040220, 0x0B1009000000A100),
    Bitboard::from_parts(0xEA09088420C00000, 0x2040028604200040),
    Bitboard::from_parts(0x00189410A0484020, 0x0005808003000100),
    Bitboard::from_parts(0x0034558200122011, 0x80000808D4000C08),
    Bitboard::from_parts(0x000224C302000001, 0x0200081384002048),
    Bitboard::from_parts(0x1881221020000090, 0x2080060220095018),
    Bitboard::from_parts(0x0000466040040000, 0x00204800000010A0),
    Bitboard::from_parts(0xA1003042625408C4, 0x0040800001804200),
    Bitboard::from_parts(0x08A015A411800421, 0x206808A000B5C080),
    Bitboard::from_parts(0x12202062A4000000, 0x1060841010010200),
    Bitboard::from_parts(0x4700302912810200, 0x9000050641080000),
    Bitboard::from_parts(0x840E818211020000, 0x4A12040800060000),
    Bitboard::from_parts(0x08204412402A0400, 0x208400A010000001),
    Bitboard::from_parts(0x06C0130864800400, 0x0000048024400010),
    Bitboard::from_parts(0x000C010220920198, 0x0000084000A08000),
    Bitboard::from_parts(0x0040851022104100, 0x8202088008020000),
    Bitboard::from_parts(0x0004081840090000, 0x004008000000000A),
    Bitboard::from_parts(0x400000102003C404, 0x4001201280800082),
    Bitboard::from_parts(0x0039915222114200, 0x2001020088D20044),
    Bitboard::from_parts(0x0810088800A54900, 0x4C00800000000000),
    Bitboard::from_parts(0x01480020C1028000, 0x1041412400848A00),
    Bitboard::from_parts(0x000200190A241002, 0x1000600410001881),
    Bitboard::from_parts(0x000200190A241002, 0x1000600400041881),
    Bitboard::from_parts(0x0002000010221020, 0x0000200040080220),
    Bitboard::from_parts(0x00400A0063423444, 0x0041002C15811008),
    Bitboard::from_parts(0x8408022CD3220272, 0x0080000000008802),
    Bitboard::from_parts(0x4A00004010179A10, 0x0100000800040008),
    Bitboard::from_parts(0x4000014402494220, 0x1000284880004200),
    Bitboard::from_parts(0x202060C0C1013082, 0x4010204109000200),
    Bitboard::from_parts(0x82A0000000462041, 0x2200010900210882),
    Bitboard::from_parts(0x0002100001124860, 0x0000482060002002),
    Bitboard::from_parts(0x24000000008010C8, 0x00002400008000A0),
    Bitboard::from_parts(0x0088400012084408, 0x200C004801000101),
    Bitboard::from_parts(0x200000408422442E, 0x2000000208809000),
    Bitboard::from_parts(0x0800300000112A99, 0x0884400100011A80),
    Bitboard::from_parts(0x2120080081080428, 0x9400800000161402),
    Bitboard::from_parts(0x8140044080142052, 0x84C0402026940104),
    Bitboard::from_parts(0x108481218460E780, 0x450000C000091C98),
    Bitboard::from_parts(0x0000400400202040, 0x21A00493280C2008),
    Bitboard::from_parts(0x41460100E2202013, 0x2010104008014000),
    Bitboard::from_parts(0x0080240000021009, 0x10002B000041B480),
    Bitboard::from_parts(0x040C800010002004, 0x12640404A0010080),
    Bitboard::from_parts(0x4000A01800051004, 0x9240000006008428),
    Bitboard::from_parts(0x5280000000200813, 0x1514000202081248),
    Bitboard::from_parts(0x4006840000003114, 0x00B4000020110000),
    Bitboard::from_parts(0x04040801000A2486, 0x419680000C040000),
    Bitboard::from_parts(0x4001000000804101, 0x2A13142028000000),
    Bitboard::from_parts(0x0880012000000081, 0x454808C800020800),
    Bitboard::from_parts(0x0210000010400008, 0x9089040854800880),
    Bitboard::from_parts(0xC020310020641048, 0x1108100040010940),
    Bitboard::from_parts(0x0201824040004009, 0x04109089000000C0),
    Bitboard::from_parts(0x0600046000020281, 0x0201246020420400),
    Bitboard::from_parts(0x04A0000018302002, 0x015308011A011062),
    Bitboard::from_parts(0x6100000011000502, 0x0150224801032048),
    Bitboard::from_parts(0x0001010000009000, 0x9D409000004B0800),
    Bitboard::from_parts(0x2008080108044000, 0x8819C00110000000),
    Bitboard::from_parts(0x0800000005043090, 0x1049000040200000),
    Bitboard::from_parts(0x0100000201200300, 0x15088C283040C000),
    Bitboard::from_parts(0xC0040A0410400090, 0x0844850000801001),
    Bitboard::from_parts(0x0E28500304880000, 0x142A440012400200),
    Bitboard::from_parts(0x0E28500304880000, 0x042A440212400200),
    Bitboard::from_parts(0x2002000010082200, 0x05D2090084008001),
    Bitboard::from_parts(0x5000000420004020, 0x02B3044000021900),
    Bitboard::from_parts(0x1100000A08003809, 0x2056A21800008065),
    Bitboard::from_parts(0x0500520018002900, 0x02A8544221024000),
    Bitboard::from_parts(0x0200002040981008, 0x0010624080400880),
    Bitboard::from_parts(0x4C25100000503845, 0x48505620010020A8),
    Bitboard::from_parts(0x0000080128008212, 0x0318930800201481),
    Bitboard::from_parts(0x24800404A0014000, 0x0102510600000022),
    Bitboard::from_parts(0x0000400014004021, 0x940216C804002002),
    Bitboard::from_parts(0x000011A401010400, 0x200B1CA100000002),
    Bitboard::from_parts(0x0020108001000020, 0x851A866140080000),
];

const KNIGHT_TO_MAGICS_INIT: [Bitboard; BOARD_LEN] = [
    Bitboard::from_parts(0x00376C0000480001, 0x0880010061200001),
    Bitboard::from_parts(0x0031800000419802, 0x1045004486220000),
    Bitboard::from_parts(0x0499840C00040020, 0x0000480288204041),
    Bitboard::from_parts(0x0093100000100202, 0x40000004000000A0),
    Bitboard::from_parts(0x2129900100320000, 0x2808002002A00120),
    Bitboard::from_parts(0x0203240002068000, 0x0001D10108800108),
    Bitboard::from_parts(0x0001964090001118, 0x7002040148001205),
    Bitboard::from_parts(0x0540CC2040000001, 0x0208902A02886205),
    Bitboard::from_parts(0x0880AF8102030000, 0x0680000002000388),
    Bitboard::from_parts(0x2C00107054117186, 0x0472208000024020),
    Bitboard::from_parts(0xB000196040104004, 0x5000001080300028),
    Bitboard::from_parts(0x1090420810000040, 0x8800043010004000),
    Bitboard::from_parts(0x0840810200480040, 0x0801020002608000),
    Bitboard::from_parts(0x04100088C0802000, 0x03C2004108292000),
    Bitboard::from_parts(0x0A11124202400C01, 0x0006148004100020),
    Bitboard::from_parts(0x0101128860010001, 0x24003060000028A0),
    Bitboard::from_parts(0x5102466642401000, 0xA020100020240264),
    Bitboard::from_parts(0x00A1085280050288, 0x40802810D0000004),
    Bitboard::from_parts(0x00214004A9000100, 0x1600004008002E80),
    Bitboard::from_parts(0x0009000420008840, 0x4881300000800210),
    Bitboard::from_parts(0x94080C0100000480, 0x2044412202002000),
    Bitboard::from_parts(0x6448800110400100, 0x0000000200106400),
    Bitboard::from_parts(0x000100008A041300, 0x11101401100C1090),
    Bitboard::from_parts(0x4280900041000000, 0x60002410002400C0),
    Bitboard::from_parts(0x08C0488120024214, 0x0008414880203291),
    Bitboard::from_parts(0x0400420008100290, 0x1002045368140101),
    Bitboard::from_parts(0x8001930019490445, 0x040061000C000104),
    Bitboard::from_parts(0x00103040126E22A3, 0x000002008420C3B0),
    Bitboard::from_parts(0x094811605A014100, 0x0800200020504000),
    Bitboard::from_parts(0x20A1022101040000, 0x00203082D8080080),
    Bitboard::from_parts(0x0001C22080422008, 0x2020000400000215),
    Bitboard::from_parts(0x2002810C03200004, 0xC020800D00800000),
    Bitboard::from_parts(0x8121028100114080, 0x5010280481100082),
    Bitboard::from_parts(0x2410204448084080, 0x000400A801B24AC0),
    Bitboard::from_parts(0x9242002000049000, 0x110830A40040A100),
    Bitboard::from_parts(0x048010505009C000, 0x2001000012034000),
    Bitboard::from_parts(0x82A4011B1C412000, 0x30110082060A2002),
    Bitboard::from_parts(0xC008800204391000, 0x0C40020490000320),
    Bitboard::from_parts(0x4822000D14C18021, 0x0000080007860100),
    Bitboard::from_parts(0x0090000440102220, 0x9304000804200180),
    Bitboard::from_parts(0x2040012381001282, 0x04804080104A4001),
    Bitboard::from_parts(0x8804008142E90810, 0x060202A089400000),
    Bitboard::from_parts(0x4000005288008460, 0x420A0C4040000000),
    Bitboard::from_parts(0x0801021809100408, 0x9600046000284400),
    Bitboard::from_parts(0x9000004026400608, 0xC800002422248286),
    Bitboard::from_parts(0x001008000242012D, 0x1240080242000548),
    Bitboard::from_parts(0x0040006002210044, 0x0400008000408000),
    Bitboard::from_parts(0x0040006002210044, 0x0601008000408000),
    Bitboard::from_parts(0x0000200008408189, 0x0002000022000024),
    Bitboard::from_parts(0x0000200008408189, 0x0002080022000020),
    Bitboard::from_parts(0x1208010040122808, 0x4080424582000080),
    Bitboard::from_parts(0x0C04290018902002, 0x4204100000000000),
    Bitboard::from_parts(0x2002000080182001, 0x1154005000013100),
    Bitboard::from_parts(0x050682C125125402, 0x6019410002308020),
    Bitboard::from_parts(0x440C400000015880, 0xA9CC00150A080410),
    Bitboard::from_parts(0x0000440400044C00, 0x2000080040100501),
    Bitboard::from_parts(0x0000440400044C10, 0x2000080040100500),
    Bitboard::from_parts(0x0070020221504231, 0x8804501401000108),
    Bitboard::from_parts(0x802A000400002000, 0x24C2000001000000),
    Bitboard::from_parts(0x0802008005009005, 0x0242031008001000),
    Bitboard::from_parts(0x0800000000300482, 0x9203408100100013),
    Bitboard::from_parts(0x2002001888002442, 0x0084820010040000),
    Bitboard::from_parts(0x02005400041404C8, 0x0684000202310040),
    Bitboard::from_parts(0x001001440101010C, 0x0034444800000100),
    Bitboard::from_parts(0x0000030000020045, 0x00211000002C0800),
    Bitboard::from_parts(0x0800704010844022, 0x4810A00000020000),
    Bitboard::from_parts(0xE00A810014000512, 0x0208402410204220),
    Bitboard::from_parts(0x2082000900000108, 0x4024500444001400),
    Bitboard::from_parts(0x8040002000401004, 0x8002110011010809),
    Bitboard::from_parts(0x000C200007410002, 0x1004404404480000),
    Bitboard::from_parts(0x0268502400100021, 0x084A201840802080),
    Bitboard::from_parts(0xB080420104100502, 0x2901310038803052),
    Bitboard::from_parts(0x0080800000000000, 0x6602A44003811000),
    Bitboard::from_parts(0xA00004085410000A, 0x41804A020060C540),
    Bitboard::from_parts(0x00852620805C008A, 0xC40A682004014006),
    Bitboard::from_parts(0x0000840204000226, 0x0800044801090460),
    Bitboard::from_parts(0x0000842204000026, 0x0800044801090460),
    Bitboard::from_parts(0x0008400140000018, 0x0220C91004810800),
    Bitboard::from_parts(0x0008400140000018, 0x0220891004800800),
    Bitboard::from_parts(0x0000180202001008, 0x0263410200040060),
    Bitboard::from_parts(0x000804C001000000, 0x017600A208008084),
    Bitboard::from_parts(0x0000010000020010, 0x00EEC00001020220),
    Bitboard::from_parts(0x0182400000081102, 0x0061801124000088),
    Bitboard::from_parts(0x0108084604240181, 0x4032402000500400),
    Bitboard::from_parts(0x020000040018A404, 0x2126413000200414),
    Bitboard::from_parts(0x0004010018000004, 0x400C58201000A800),
    Bitboard::from_parts(0x0000102200440200, 0x00C65940200C4000),
    Bitboard::from_parts(0x9018511020008110, 0x2103130020180000),
    Bitboard::from_parts(0x0000102200460200, 0x00C65940000C4000),
    Bitboard::from_parts(0x1000002048040400, 0x00015F8040A04024),
];
