use std::fs;
use std::hash::{Hash, Hasher};
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::board::{BOARD_LEN, Color, Piece, PieceKind, Position, Square};

pub const DEFAULT_NNUE_FILE_NAME: &str = "xiangqi-c07e94a5c7cb.nnue";
pub const DEFAULT_NNUE_ENV: &str = "DOGPAW_NNUE";
const NNUE_FILE_VERSION: u32 = 0x7AF3_2F20;
const NNUE_FEATURE_SET_HASH: u32 = 0x5f23_4cb8;
const NNUE_OUTPUT_SCALE: i32 = 16;
const NNUE_WEIGHT_SCALE_BITS: i32 = 6;
const NNUE_TRANSFORMED_FEATURE_DIMS: usize = 512;
const NNUE_COMBINED_FEATURE_DIMS: usize = NNUE_TRANSFORMED_FEATURE_DIMS * 2;
const NNUE_PSQT_BUCKETS: usize = 8;
const NNUE_NETWORK_BUCKETS: usize = 8;
const NNUE_PIECE_INDICES: usize = 1170;
const NNUE_FEATURE_DIMENSIONS: usize = 10530;
const NNUE_MAX_PIECES: usize = 32;
const NNUE_HIDDEN1_DIMS: usize = 16;
const NNUE_HIDDEN2_DIMS: usize = 32;

#[derive(Debug, Clone)]
pub(crate) struct NnueAccumulatorState {
    pub(crate) network_id: u64,
    pub(crate) computed: [bool; 2],
    pub(crate) accumulation: [[i16; NNUE_TRANSFORMED_FEATURE_DIMS]; 2],
    pub(crate) psqt: [[i32; NNUE_PSQT_BUCKETS]; 2],
}

impl Default for NnueAccumulatorState {
    fn default() -> Self {
        Self {
            network_id: 0,
            computed: [false; 2],
            accumulation: [[0; NNUE_TRANSFORMED_FEATURE_DIMS]; 2],
            psqt: [[0; NNUE_PSQT_BUCKETS]; 2],
        }
    }
}

#[derive(Debug, thiserror::Error)]
pub enum NnueError {
    #[error("nnue data is truncated")]
    Truncated,
    #[error("unsupported nnue version 0x{0:x}")]
    UnsupportedVersion(u32),
    #[error("unsupported nnue hash 0x{0:x}")]
    UnsupportedHash(u32),
    #[error("unexpected transformer hash 0x{0:x}")]
    UnexpectedTransformerHash(u32),
    #[error("unexpected network hash 0x{0:x} in bucket {1}")]
    UnexpectedBucketHash(u32, usize),
    #[error("nnue file has trailing bytes")]
    TrailingBytes,
    #[error("nnue evaluation requires exactly one king per side")]
    InapplicablePosition,
    #[error("{0}")]
    Io(String),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NnueStatus {
    pub loaded: bool,
    pub configured_file: String,
    pub loaded_file: String,
    pub default_file: String,
    pub description: String,
    pub error: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NnueTrace {
    pub bucket: usize,
    pub psqt: i32,
    pub positional: i32,
    pub raw: i32,
    pub white_perspective: i32,
    pub final_score: i32,
    pub output_scale: i32,
    pub weight_scale_bits: i32,
    pub file: String,
    pub description: String,
}

#[derive(Debug, Clone, Copy)]
pub(crate) struct NnueEvaluation {
    pub(crate) bucket: usize,
    pub(crate) psqt: i32,
    pub(crate) positional: i32,
}

#[derive(Debug, Clone)]
struct FeatureTransformer {
    biases: Vec<i16>,
    weights: Vec<i16>,
    psqt_weights: Vec<i32>,
}

#[derive(Debug, Clone)]
struct AffineLayer {
    input_dimensions: usize,
    output_dimensions: usize,
    padded_input_dimensions: usize,
    biases: Vec<i32>,
    weights: Vec<i8>,
    weights_by_input: Vec<i8>,
}

#[derive(Debug, Clone)]
struct BucketNetwork {
    hidden1: AffineLayer,
    hidden2: AffineLayer,
    output: AffineLayer,
}

#[derive(Debug, Clone)]
pub struct NnueNetwork {
    id: u64,
    name: String,
    loaded_file: String,
    description: String,
    transformer: FeatureTransformer,
    buckets: Vec<BucketNetwork>,
}

impl NnueNetwork {
    pub fn default_network() -> Result<Self, NnueError> {
        Self::from_file(default_nnue_file()?)
    }

    pub fn from_file(path: impl AsRef<Path>) -> Result<Self, NnueError> {
        let path = path.as_ref();
        let bytes = fs::read(path).map_err(|err| NnueError::Io(err.to_string()))?;
        let file_name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or(DEFAULT_NNUE_FILE_NAME)
            .to_string();
        Self::from_bytes(file_name, path.display().to_string(), &bytes)
    }

    pub fn from_bytes(
        name: impl Into<String>,
        loaded_file: impl Into<String>,
        data: &[u8],
    ) -> Result<Self, NnueError> {
        let name = name.into();
        let loaded_file = loaded_file.into();
        let mut reader = Reader::new(data);
        let version = reader.read_u32()?;
        if version != NNUE_FILE_VERSION {
            return Err(NnueError::UnsupportedVersion(version));
        }

        let hash = reader.read_u32()?;
        if hash != nnue_overall_hash() {
            return Err(NnueError::UnsupportedHash(hash));
        }

        let description_len = reader.read_u32()? as usize;
        let description = String::from_utf8_lossy(reader.read_bytes(description_len)?).to_string();

        let transformer_hash = reader.read_u32()?;
        if transformer_hash != nnue_feature_transformer_hash() {
            return Err(NnueError::UnexpectedTransformerHash(transformer_hash));
        }

        let transformer = FeatureTransformer {
            biases: reader.read_i16_vec(NNUE_TRANSFORMED_FEATURE_DIMS)?,
            weights: reader
                .read_i16_vec(NNUE_TRANSFORMED_FEATURE_DIMS * NNUE_FEATURE_DIMENSIONS)?,
            psqt_weights: reader.read_i32_vec(NNUE_FEATURE_DIMENSIONS * NNUE_PSQT_BUCKETS)?,
        };

        let mut buckets = Vec::with_capacity(NNUE_NETWORK_BUCKETS);
        for index in 0..NNUE_NETWORK_BUCKETS {
            let block_hash = reader.read_u32()?;
            if block_hash != nnue_network_hash() {
                return Err(NnueError::UnexpectedBucketHash(block_hash, index));
            }
            buckets.push(BucketNetwork {
                hidden1: read_affine_layer(
                    &mut reader,
                    NNUE_COMBINED_FEATURE_DIMS,
                    NNUE_HIDDEN1_DIMS,
                )?,
                hidden2: read_affine_layer(&mut reader, NNUE_HIDDEN1_DIMS, NNUE_HIDDEN2_DIMS)?,
                output: read_affine_layer(&mut reader, NNUE_HIDDEN2_DIMS, 1)?,
            });
        }

        if !reader.is_empty() {
            return Err(NnueError::TrailingBytes);
        }

        Ok(Self {
            id: compute_network_id(&name, &loaded_file, &description),
            name,
            loaded_file,
            description,
            transformer,
            buckets,
        })
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn loaded_file(&self) -> &str {
        &self.loaded_file
    }

    pub fn description(&self) -> &str {
        &self.description
    }

    pub fn evaluate(&self, position: &mut Position) -> Result<(i32, NnueTrace), NnueError> {
        let evaluation = self.evaluate_value(position)?;
        let raw = evaluation.psqt + evaluation.positional;
        let score = raw / NNUE_OUTPUT_SCALE;
        let white_perspective = if position.side_to_move() == Color::White {
            score
        } else {
            -score
        };

        Ok((
            score,
            NnueTrace {
                bucket: evaluation.bucket,
                psqt: evaluation.psqt,
                positional: evaluation.positional,
                raw,
                white_perspective,
                final_score: score,
                output_scale: NNUE_OUTPUT_SCALE,
                weight_scale_bits: NNUE_WEIGHT_SCALE_BITS,
                file: self.loaded_file.clone(),
                description: self.description.clone(),
            },
        ))
    }

    // Let score-only callers eliminate the intermediate evaluation result.
    #[inline(always)]
    pub(crate) fn evaluate_value(
        &self,
        position: &mut Position,
    ) -> Result<NnueEvaluation, NnueError> {
        if position.piece_counts()[Color::White.index()][PieceKind::King.index()] != 1
            || position.piece_counts()[Color::Black.index()][PieceKind::King.index()] != 1
        {
            return Err(NnueError::InapplicablePosition);
        }

        self.ensure_state(position);

        let bucket = bucket_for_position(position);
        let mut input = [0_u8; NNUE_COMBINED_FEATURE_DIMS];
        let (white_psqt, black_psqt, psqt) = if position.side_to_move() == Color::White {
            let white = self.transform(
                position,
                Color::White,
                &mut input[..NNUE_TRANSFORMED_FEATURE_DIMS],
            );
            let black = self.transform(
                position,
                Color::Black,
                &mut input[NNUE_TRANSFORMED_FEATURE_DIMS..],
            );
            let psqt = (white[bucket] - black[bucket]) / 2;
            (white, black, psqt)
        } else {
            let black = self.transform(
                position,
                Color::Black,
                &mut input[..NNUE_TRANSFORMED_FEATURE_DIMS],
            );
            let white = self.transform(
                position,
                Color::White,
                &mut input[NNUE_TRANSFORMED_FEATURE_DIMS..],
            );
            let psqt = (black[bucket] - white[bucket]) / 2;
            (white, black, psqt)
        };

        let _ = (white_psqt, black_psqt);
        let layer = &self.buckets[bucket];
        let mut hidden1_raw = [0_i32; NNUE_HIDDEN1_DIMS];
        affine_forward(&input, &layer.hidden1, &mut hidden1_raw);
        let mut hidden1 = [0_u8; NNUE_HIDDEN1_DIMS];
        clipped_relu(&hidden1_raw, &mut hidden1);

        let mut hidden2_raw = [0_i32; NNUE_HIDDEN2_DIMS];
        affine_forward(&hidden1, &layer.hidden2, &mut hidden2_raw);
        let mut hidden2 = [0_u8; NNUE_HIDDEN2_DIMS];
        clipped_relu(&hidden2_raw, &mut hidden2);

        let positional = affine_forward_scalar(&hidden2, &layer.output);
        Ok(NnueEvaluation {
            bucket,
            psqt,
            positional,
        })
    }

    pub(crate) fn propagate_from_parent(
        &self,
        position: &Position,
        parent: &NnueAccumulatorState,
        moved: Piece,
        from: Square,
        to: Square,
        captured: Option<Piece>,
    ) -> NnueAccumulatorState {
        if parent.network_id != self.id {
            return NnueAccumulatorState::default();
        }

        let mut child = NnueAccumulatorState {
            network_id: self.id,
            ..NnueAccumulatorState::default()
        };

        for perspective in Color::ALL {
            let idx = perspective.index();
            if !parent.computed[idx] {
                continue;
            }
            if moved == Piece::new(perspective, PieceKind::King) {
                self.refresh_perspective(position, perspective, &mut child);
                continue;
            }

            child.accumulation[idx] = parent.accumulation[idx];
            child.psqt[idx] = parent.psqt[idx];
            self.apply_feature_delta(
                &mut child.accumulation[idx],
                &mut child.psqt[idx],
                self.feature_index(perspective, position.king_square(perspective), moved, from),
                -1,
            );
            self.apply_feature_delta(
                &mut child.accumulation[idx],
                &mut child.psqt[idx],
                self.feature_index(perspective, position.king_square(perspective), moved, to),
                1,
            );
            if let Some(captured) = captured {
                self.apply_feature_delta(
                    &mut child.accumulation[idx],
                    &mut child.psqt[idx],
                    self.feature_index(
                        perspective,
                        position.king_square(perspective),
                        captured,
                        to,
                    ),
                    -1,
                );
            }
            child.computed[idx] = true;
        }
        child
    }

    /// Prepare the position's accumulator before a search starts.
    ///
    /// Positions arriving from the UCCI/Wasm frontends may have a blank NNUE
    /// state because moves are applied before a network is loaded.  Seeding
    /// the root once lets every root child use incremental propagation instead
    /// of rebuilding both perspectives independently.
    pub(crate) fn prepare_position(&self, position: &mut Position) {
        self.ensure_state(position);
    }

    fn transform(
        &self,
        position: &Position,
        perspective: Color,
        out: &mut [u8],
    ) -> [i32; NNUE_PSQT_BUCKETS] {
        let state = position.nnue_state();
        let idx = perspective.index();
        debug_assert!(state.network_id == self.id && state.computed[idx]);
        for (index, value) in state.accumulation[idx].iter().enumerate() {
            out[index] = match *value {
                value if value <= 0 => 0,
                value if value >= 127 => 127,
                value => value as u8,
            };
        }
        state.psqt[idx]
    }

    fn ensure_state(&self, position: &mut Position) {
        if position.nnue_state().network_id == self.id
            && position.nnue_state().computed == [true; 2]
        {
            return;
        }
        if position.nnue_state().network_id != self.id {
            let mut state = NnueAccumulatorState {
                network_id: self.id,
                ..NnueAccumulatorState::default()
            };
            position.replace_nnue_state(state.clone());
            self.refresh_perspective(position, Color::White, &mut state);
            self.refresh_perspective(position, Color::Black, &mut state);
            position.replace_nnue_state(state);
            return;
        }

        let mut state = position.nnue_state().clone();
        let mut changed = false;
        for perspective in Color::ALL {
            if !state.computed[perspective.index()] {
                self.refresh_perspective(position, perspective, &mut state);
                changed = true;
            }
        }
        if changed {
            position.replace_nnue_state(state);
        }
    }

    fn refresh_perspective(
        &self,
        position: &Position,
        perspective: Color,
        state: &mut NnueAccumulatorState,
    ) {
        let idx = perspective.index();
        state.accumulation[idx].copy_from_slice(&self.transformer.biases);
        state.psqt[idx] = [0; NNUE_PSQT_BUCKETS];

        let oriented_king = orient_square(perspective, position.king_square(perspective));
        let king_base = king_base(oriented_king);
        for index in 0..BOARD_LEN {
            let sq = Square::from_index(index as u8);
            let Some(piece) = position.board()[index] else {
                continue;
            };
            let oriented_sq = orient_square(perspective, sq);
            let feature_index = king_base + piece_base(perspective, piece) + oriented_sq.index();
            self.apply_feature_delta(
                &mut state.accumulation[idx],
                &mut state.psqt[idx],
                feature_index,
                1,
            );
        }
        state.network_id = self.id;
        state.computed[idx] = true;
    }

    fn feature_index(
        &self,
        perspective: Color,
        king_sq: Square,
        piece: Piece,
        sq: Square,
    ) -> usize {
        let oriented_king = orient_square(perspective, king_sq);
        let oriented_sq = orient_square(perspective, sq);
        king_base(oriented_king) + piece_base(perspective, piece) + oriented_sq.index()
    }

    fn apply_feature_delta(
        &self,
        accumulation: &mut [i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        psqt: &mut [i32; NNUE_PSQT_BUCKETS],
        index: usize,
        sign: i16,
    ) {
        let feature_offset = index * NNUE_TRANSFORMED_FEATURE_DIMS;
        for (slot, weight) in accumulation.iter_mut().zip(
            self.transformer.weights
                [feature_offset..feature_offset + NNUE_TRANSFORMED_FEATURE_DIMS]
                .iter(),
        ) {
            *slot += sign * *weight;
        }
        let psqt_offset = index * NNUE_PSQT_BUCKETS;
        for bucket in 0..NNUE_PSQT_BUCKETS {
            psqt[bucket] += sign as i32 * self.transformer.psqt_weights[psqt_offset + bucket];
        }
    }
}

pub fn default_nnue_file() -> Result<PathBuf, NnueError> {
    if let Some(path) = std::env::var_os(DEFAULT_NNUE_ENV).filter(|value| !value.is_empty()) {
        let path = PathBuf::from(path);
        if path.is_file() {
            return Ok(path);
        }
        return Err(NnueError::Io(format!(
            "{DEFAULT_NNUE_ENV} points to missing NNUE file: {}",
            path.display()
        )));
    }

    let mut candidates = Vec::new();
    if let Ok(current_dir) = std::env::current_dir() {
        candidates.push(current_dir.join("assets").join(DEFAULT_NNUE_FILE_NAME));
        candidates.push(current_dir.join(DEFAULT_NNUE_FILE_NAME));
    }
    candidates.push(
        PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("../../assets")
            .join(DEFAULT_NNUE_FILE_NAME),
    );

    for path in candidates {
        if path.is_file() {
            return Ok(path);
        }
    }

    Err(NnueError::Io(format!(
        "default NNUE file not found; run `bash tools/download_nnue.sh` or set {DEFAULT_NNUE_ENV}"
    )))
}

fn read_affine_layer(
    reader: &mut Reader<'_>,
    input_dimensions: usize,
    output_dimensions: usize,
) -> Result<AffineLayer, NnueError> {
    let padded_input_dimensions = ceil_to_multiple(input_dimensions, 32);
    let biases = reader.read_i32_vec(output_dimensions)?;
    let weights = reader.read_i8_vec(output_dimensions * padded_input_dimensions)?;
    let mut weights_by_input = Vec::new();
    if output_dimensions > 1 {
        weights_by_input.resize(input_dimensions * output_dimensions, 0);
        for output in 0..output_dimensions {
            let row_offset = output * padded_input_dimensions;
            for input in 0..input_dimensions {
                weights_by_input[input * output_dimensions + output] = weights[row_offset + input];
            }
        }
    }
    Ok(AffineLayer {
        input_dimensions,
        output_dimensions,
        padded_input_dimensions,
        biases,
        weights,
        weights_by_input,
    })
}

fn affine_forward<const N: usize>(input: &[u8; N], layer: &AffineLayer, out: &mut [i32]) {
    out.copy_from_slice(&layer.biases);
    if layer.weights_by_input.is_empty() {
        for (output_index, value) in out.iter_mut().enumerate() {
            let offset = output_index * layer.padded_input_dimensions;
            let mut sum = *value;
            for input_index in 0..layer.input_dimensions {
                sum += layer.weights[offset + input_index] as i32 * input[input_index] as i32;
            }
            *value = sum;
        }
        return;
    }

    for input_index in 0..layer.input_dimensions {
        let value = input[input_index];
        if value == 0 {
            continue;
        }
        let offset = input_index * layer.output_dimensions;
        let vx = value as i32;
        for output_index in 0..layer.output_dimensions {
            out[output_index] += layer.weights_by_input[offset + output_index] as i32 * vx;
        }
    }
}

fn compute_network_id(name: &str, loaded_file: &str, description: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    name.hash(&mut hasher);
    loaded_file.hash(&mut hasher);
    description.hash(&mut hasher);
    hasher.finish()
}

fn affine_forward_scalar<const N: usize>(input: &[u8; N], layer: &AffineLayer) -> i32 {
    let mut sum = layer.biases[0];
    for (index, value) in input.iter().enumerate().take(layer.input_dimensions) {
        sum += layer.weights[index] as i32 * *value as i32;
    }
    sum
}

fn clipped_relu<const N: usize>(input: &[i32; N], out: &mut [u8; N]) {
    for (source, target) in input.iter().zip(out.iter_mut()) {
        let value = *source >> NNUE_WEIGHT_SCALE_BITS;
        *target = if value <= 0 {
            0
        } else if value >= 127 {
            127
        } else {
            value as u8
        };
    }
}

fn bucket_for_position(position: &Position) -> usize {
    let total_pieces = position
        .piece_counts()
        .iter()
        .map(|side| side.iter().map(|count| *count as usize).sum::<usize>())
        .sum::<usize>();
    if total_pieces == 0 {
        return 0;
    }
    ((total_pieces - 1) * NNUE_PSQT_BUCKETS / NNUE_MAX_PIECES).min(NNUE_PSQT_BUCKETS - 1)
}

fn orient_square(perspective: Color, sq: Square) -> Square {
    match perspective {
        Color::White => sq,
        Color::Black => sq.flip(),
    }
}

fn piece_base(perspective: Color, piece: Piece) -> usize {
    let index = match piece.kind {
        PieceKind::Rook => 0,
        PieceKind::Advisor => 1,
        PieceKind::Cannon => 2,
        PieceKind::Pawn => 3,
        PieceKind::Knight => 4,
        PieceKind::Bishop => 5,
        PieceKind::King => 6,
    };
    if piece.kind == PieceKind::King || piece.color == perspective {
        2 * index * BOARD_LEN
    } else {
        (2 * index + 1) * BOARD_LEN
    }
}

fn king_base(sq: Square) -> usize {
    let file = sq.file();
    let rank = sq.rank();
    ((rank as usize) * 3 + (file as usize - 3)) * NNUE_PIECE_INDICES
}

fn ceil_to_multiple(value: usize, base: usize) -> usize {
    value.div_ceil(base) * base
}

fn nnue_feature_transformer_hash() -> u32 {
    NNUE_FEATURE_SET_HASH ^ NNUE_COMBINED_FEATURE_DIMS as u32
}

fn nnue_input_slice_hash(output_dimensions: u32, offset: u32) -> u32 {
    0xEC42_E90D ^ output_dimensions ^ (offset << 10)
}

fn nnue_affine_hash(previous: u32, output_dimensions: u32) -> u32 {
    let mut hash = 0xCC03_DAE4_u32;
    hash = hash.wrapping_add(output_dimensions);
    hash ^= previous >> 1;
    hash ^= previous << 31;
    hash
}

fn nnue_clipped_relu_hash(previous: u32) -> u32 {
    0x538D_24C7_u32.wrapping_add(previous)
}

fn nnue_network_hash() -> u32 {
    let input_hash = nnue_input_slice_hash(NNUE_COMBINED_FEATURE_DIMS as u32, 0);
    let hidden1_affine_hash = nnue_affine_hash(input_hash, NNUE_HIDDEN1_DIMS as u32);
    let hidden1_hash = nnue_clipped_relu_hash(hidden1_affine_hash);
    let hidden2_affine_hash = nnue_affine_hash(hidden1_hash, NNUE_HIDDEN2_DIMS as u32);
    let hidden2_hash = nnue_clipped_relu_hash(hidden2_affine_hash);
    nnue_affine_hash(hidden2_hash, 1)
}

fn nnue_overall_hash() -> u32 {
    nnue_feature_transformer_hash() ^ nnue_network_hash()
}

struct Reader<'a> {
    data: &'a [u8],
    offset: usize,
}

impl<'a> Reader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self { data, offset: 0 }
    }

    fn is_empty(&self) -> bool {
        self.offset == self.data.len()
    }

    fn read_bytes(&mut self, len: usize) -> Result<&'a [u8], NnueError> {
        if self.offset + len > self.data.len() {
            return Err(NnueError::Truncated);
        }
        let bytes = &self.data[self.offset..self.offset + len];
        self.offset += len;
        Ok(bytes)
    }

    fn read_u32(&mut self) -> Result<u32, NnueError> {
        let bytes = self.read_bytes(4)?;
        Ok(u32::from_le_bytes(bytes.try_into().expect("4-byte slice")))
    }

    fn read_i8_vec(&mut self, len: usize) -> Result<Vec<i8>, NnueError> {
        Ok(self
            .read_bytes(len)?
            .iter()
            .map(|value| *value as i8)
            .collect())
    }

    fn read_i16_vec(&mut self, len: usize) -> Result<Vec<i16>, NnueError> {
        let bytes = self.read_bytes(len * 2)?;
        Ok(bytes
            .chunks_exact(2)
            .map(|chunk| i16::from_le_bytes(chunk.try_into().expect("2-byte slice")))
            .collect())
    }

    fn read_i32_vec(&mut self, len: usize) -> Result<Vec<i32>, NnueError> {
        let bytes = self.read_bytes(len * 4)?;
        Ok(bytes
            .chunks_exact(4)
            .map(|chunk| i32::from_le_bytes(chunk.try_into().expect("4-byte slice")))
            .collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board::Position;

    #[test]
    fn default_network_loads() {
        let network = NnueNetwork::default_network().unwrap();
        assert_eq!(network.name(), DEFAULT_NNUE_FILE_NAME);
        assert!(network.description().contains("halfka") || !network.description().is_empty());
    }

    #[test]
    fn propagated_accumulator_matches_full_refresh() {
        let network = NnueNetwork::default_network().unwrap();

        let mut parent = Position::default();
        network.prepare_position(&mut parent);
        let (parent_score, _) = network.evaluate(&mut parent).unwrap();
        assert_eq!(parent_score, 106);

        let mv = parent.parse_uci_move("a0a1").unwrap();
        let moved = parent.piece_at(mv.from()).unwrap();
        let captured = parent.piece_at(mv.to());
        let parent_state = parent.nnue_state().clone();

        let mut propagated = parent.clone();
        propagated.do_move(mv).unwrap();
        let child_state = network.propagate_from_parent(
            &propagated,
            &parent_state,
            moved,
            mv.from(),
            mv.to(),
            captured,
        );
        propagated.replace_nnue_state(child_state);
        let (propagated_score, propagated_trace) = network.evaluate(&mut propagated).unwrap();

        let mut refreshed = Position::default();
        refreshed.do_move(mv).unwrap();
        let (refreshed_score, refreshed_trace) = network.evaluate(&mut refreshed).unwrap();

        assert_eq!(propagated_score, refreshed_score);
        assert_eq!(propagated_trace.psqt, refreshed_trace.psqt);
        assert_eq!(propagated_trace.positional, refreshed_trace.positional);
        assert_eq!(propagated_trace.raw, refreshed_trace.raw);
    }

    #[test]
    fn propagated_accumulator_matches_full_refresh_with_move_history() {
        let network = NnueNetwork::default_network().unwrap();
        let mut position = Position::default();
        position
            .apply_uci_moves(
                "h2e2 h9g7 h0g2 i9h9 b2d2 b9c7 b0c2 a9b9 a0b0 b7b3 c3c4 g6g5 \
                 c2d4 b9b4 d4c2 b4b5 c2d4 b5b4 i0h0 h7h3 f0e1 g9e7 d4c6 b4c4 \
                 c6e7 c9e7 b0b3 g5g4 g2i1 h3h5 c0a2 g4g3 e3e4 g7f5"
                    .split_whitespace(),
            )
            .unwrap();

        for move_text in ["b3g3", "f5g3", "a2c4"] {
            network.evaluate(&mut position).unwrap();
            let mv = position.parse_uci_move(move_text).unwrap();
            position.do_move(mv).unwrap();
            let (moved, captured, parent_state) = position.last_undo_snapshot().unwrap();
            let child_state = network.propagate_from_parent(
                &position,
                parent_state,
                moved,
                mv.from(),
                mv.to(),
                captured,
            );
            position.replace_nnue_state(child_state);

            let (_, propagated_trace) = network.evaluate(&mut position).unwrap();
            let mut refreshed = Position::from_fen(&position.to_fen()).unwrap();
            let (_, refreshed_trace) = network.evaluate(&mut refreshed).unwrap();

            assert_eq!(
                propagated_trace.raw, refreshed_trace.raw,
                "incremental NNUE mismatch after {move_text}"
            );
        }
    }
}
