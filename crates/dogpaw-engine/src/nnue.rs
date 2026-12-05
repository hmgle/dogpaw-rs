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

#[repr(C, align(64))]
#[derive(Debug, Clone)]
pub(crate) struct NnueAccumulatorState {
    pub(crate) accumulation: [[i16; NNUE_TRANSFORMED_FEATURE_DIMS]; 2],
    pub(crate) psqt: [[i32; NNUE_PSQT_BUCKETS]; 2],
    pub(crate) network_id: u64,
    pub(crate) computed: [bool; 2],
}

impl Default for NnueAccumulatorState {
    fn default() -> Self {
        Self {
            accumulation: [[0; NNUE_TRANSFORMED_FEATURE_DIMS]; 2],
            psqt: [[0; NNUE_PSQT_BUCKETS]; 2],
            network_id: 0,
            computed: [false; 2],
        }
    }
}

#[repr(C, align(64))]
#[derive(Debug, Clone)]
struct AlignedFeatureRow([i16; NNUE_TRANSFORMED_FEATURE_DIMS]);

#[repr(C, align(32))]
#[derive(Debug, Clone, Copy)]
struct AlignedPsqtRow([i32; NNUE_PSQT_BUCKETS]);

#[cfg(target_arch = "x86_64")]
#[repr(C, align(64))]
#[derive(Debug, Clone, Copy)]
struct AlignedI8Block([i8; 64]);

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
    biases: AlignedFeatureRow,
    weights: Vec<AlignedFeatureRow>,
    psqt_weights: Vec<AlignedPsqtRow>,
}

#[derive(Debug, Clone)]
struct AffineLayer {
    input_dimensions: usize,
    output_dimensions: usize,
    padded_input_dimensions: usize,
    biases: Vec<i32>,
    weights: Vec<i8>,
    weights_by_input: Vec<i8>,
    #[cfg(target_arch = "x86_64")]
    weights_packed_4x8: Vec<AlignedI8Block>,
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
    #[cfg(target_arch = "x86_64")]
    use_avx2: bool,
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

        let raw_biases = reader.read_i16_vec(NNUE_TRANSFORMED_FEATURE_DIMS)?;
        let mut biases_arr = [0_i16; NNUE_TRANSFORMED_FEATURE_DIMS];
        biases_arr.copy_from_slice(&raw_biases);

        let raw_weights =
            reader.read_i16_vec(NNUE_TRANSFORMED_FEATURE_DIMS * NNUE_FEATURE_DIMENSIONS)?;
        let mut weights = Vec::with_capacity(NNUE_FEATURE_DIMENSIONS);
        for chunk in raw_weights.chunks_exact(NNUE_TRANSFORMED_FEATURE_DIMS) {
            let mut row = [0_i16; NNUE_TRANSFORMED_FEATURE_DIMS];
            row.copy_from_slice(chunk);
            weights.push(AlignedFeatureRow(row));
        }

        let raw_psqt = reader.read_i32_vec(NNUE_FEATURE_DIMENSIONS * NNUE_PSQT_BUCKETS)?;
        let mut psqt_weights = Vec::with_capacity(NNUE_FEATURE_DIMENSIONS);
        for chunk in raw_psqt.chunks_exact(NNUE_PSQT_BUCKETS) {
            let mut row = [0_i32; NNUE_PSQT_BUCKETS];
            row.copy_from_slice(chunk);
            psqt_weights.push(AlignedPsqtRow(row));
        }

        let transformer = FeatureTransformer {
            biases: AlignedFeatureRow(biases_arr),
            weights,
            psqt_weights,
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
            #[cfg(target_arch = "x86_64")]
            use_avx2: std::arch::is_x86_feature_detected!("avx2"),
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
        let state = position.nnue_state();
        let (first_idx, second_idx) = if position.side_to_move() == Color::White {
            (Color::White.index(), Color::Black.index())
        } else {
            (Color::Black.index(), Color::White.index())
        };
        debug_assert!(
            state.network_id == self.id && state.computed[first_idx] && state.computed[second_idx]
        );
        let psqt = (state.psqt[first_idx][bucket] - state.psqt[second_idx][bucket]) / 2;
        let layer = &self.buckets[bucket];
        let positional = self.evaluate_layers(
            &state.accumulation[first_idx],
            &state.accumulation[second_idx],
            layer,
        );
        Ok(NnueEvaluation {
            bucket,
            psqt,
            positional,
        })
    }

    fn evaluate_layers(
        &self,
        first_acc: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        second_acc: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        layer: &BucketNetwork,
    ) -> i32 {
        #[cfg(target_arch = "x86_64")]
        if self.use_avx2 {
            // SAFETY: `self.use_avx2` is set via `is_x86_feature_detected!("avx2")`.
            return unsafe { avx2::evaluate_layers_avx2(first_acc, second_acc, layer) };
        }
        let mut input = [0_u8; NNUE_COMBINED_FEATURE_DIMS];
        transform_slice_scalar(first_acc, &mut input[..NNUE_TRANSFORMED_FEATURE_DIMS]);
        transform_slice_scalar(second_acc, &mut input[NNUE_TRANSFORMED_FEATURE_DIMS..]);
        forward_layers_scalar(&input, layer)
    }

    /// Prepare the position's accumulator before a search starts.
    ///
    /// Seeding the root once lets every lazily evaluated child propagate
    /// incrementally instead of rebuilding both perspectives from scratch.
    pub(crate) fn prepare_position(&self, position: &mut Position) {
        self.ensure_state(position);
    }

    fn ensure_state(&self, position: &mut Position) {
        let state = position.nnue_state();
        if state.network_id == self.id && state.computed == [true; 2] {
            return;
        }

        const MAX_LAZY_CHAIN: usize = 8;
        let (board, occupied_u128, king_sq, cur_ply, states, undo_stack) =
            position.nnue_parts_mut();

        if states[cur_ply].network_id != self.id {
            states[cur_ply].network_id = self.id;
            states[cur_ply].computed = [false; 2];
        }

        for perspective in Color::ALL {
            let p = perspective.index();
            if states[cur_ply].computed[p] {
                continue;
            }

            let own_king = Piece::new(perspective, PieceKind::King);
            let mut ancestor = None;
            let min_ply = cur_ply.saturating_sub(MAX_LAZY_CHAIN);
            let mut k = cur_ply;
            while k > min_ply {
                let undo = &undo_stack[k - 1];
                if undo.moved == own_king {
                    break;
                }
                k -= 1;
                if states[k].network_id == self.id && states[k].computed[p] {
                    ancestor = Some(k);
                    break;
                }
            }

            if let Some(anc) = ancestor {
                let king = king_sq[p];
                for step in (anc + 1)..=cur_ply {
                    let undo = &undo_stack[step - 1];
                    let from_feat =
                        self.feature_index(perspective, king, undo.moved, undo.mv.from());
                    let to_feat = self.feature_index(perspective, king, undo.moved, undo.mv.to());
                    let cap_feat = undo
                        .captured
                        .map(|cap| self.feature_index(perspective, king, cap, undo.mv.to()));
                    let (left, right) = states.split_at_mut(step);
                    let parent = &left[step - 1];
                    let child = &mut right[0];
                    if child.network_id != self.id {
                        child.network_id = self.id;
                        child.computed = [false; 2];
                    }
                    self.apply_move_delta(
                        &parent.accumulation[p],
                        &parent.psqt[p],
                        &mut child.accumulation[p],
                        &mut child.psqt[p],
                        from_feat,
                        to_feat,
                        cap_feat,
                    );
                    child.computed[p] = true;
                }
            } else {
                self.refresh_perspective_in_place(
                    board,
                    occupied_u128,
                    king_sq[p],
                    perspective,
                    &mut states[cur_ply],
                );
            }
        }
    }

    fn refresh_perspective_in_place(
        &self,
        board: &[Option<Piece>; BOARD_LEN],
        mut occupied: u128,
        king_sq: Square,
        perspective: Color,
        state: &mut NnueAccumulatorState,
    ) {
        let idx = perspective.index();
        state.accumulation[idx].copy_from_slice(&self.transformer.biases.0);
        state.psqt[idx] = [0; NNUE_PSQT_BUCKETS];

        let oriented_king = orient_square(perspective, king_sq);
        let king_base = king_base(oriented_king);
        while occupied != 0 {
            let index = occupied.trailing_zeros() as usize;
            occupied &= occupied - 1;
            let piece = board[index].expect("occupied piece");
            let oriented_sq = orient_square(perspective, Square::from_index(index as u8));
            let feature_index = king_base + piece_base(perspective, piece) + oriented_sq.index();
            self.add_feature(
                &mut state.accumulation[idx],
                &mut state.psqt[idx],
                feature_index,
            );
        }
        state.network_id = self.id;
        state.computed[idx] = true;
    }

    #[inline(always)]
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

    fn add_feature(
        &self,
        accumulation: &mut [i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        psqt: &mut [i32; NNUE_PSQT_BUCKETS],
        index: usize,
    ) {
        let w = &self.transformer.weights[index].0;
        let pw = &self.transformer.psqt_weights[index].0;
        #[cfg(target_arch = "x86_64")]
        if self.use_avx2 {
            // SAFETY: `self.use_avx2` is set via `is_x86_feature_detected!("avx2")`.
            unsafe { avx2::add_feature_avx2(accumulation, psqt, w, pw) };
            return;
        }
        for (slot, weight) in accumulation.iter_mut().zip(w.iter()) {
            *slot += *weight;
        }
        for bucket in 0..NNUE_PSQT_BUCKETS {
            psqt[bucket] += pw[bucket];
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn apply_move_delta(
        &self,
        src_acc: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        src_psqt: &[i32; NNUE_PSQT_BUCKETS],
        dst_acc: &mut [i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        dst_psqt: &mut [i32; NNUE_PSQT_BUCKETS],
        from_index: usize,
        to_index: usize,
        cap_index: Option<usize>,
    ) {
        let wf = &self.transformer.weights[from_index].0;
        let wt = &self.transformer.weights[to_index].0;
        let pf = &self.transformer.psqt_weights[from_index].0;
        let pt = &self.transformer.psqt_weights[to_index].0;

        if let Some(cap) = cap_index {
            let wc = &self.transformer.weights[cap].0;
            let pc = &self.transformer.psqt_weights[cap].0;
            #[cfg(target_arch = "x86_64")]
            if self.use_avx2 {
                // SAFETY: `self.use_avx2` is set via `is_x86_feature_detected!("avx2")`.
                unsafe {
                    avx2::sub_add_sub_avx2(
                        src_acc, src_psqt, dst_acc, dst_psqt, wf, wt, wc, pf, pt, pc,
                    )
                };
                return;
            }
            for i in 0..NNUE_TRANSFORMED_FEATURE_DIMS {
                dst_acc[i] = src_acc[i] - wf[i] + wt[i] - wc[i];
            }
            for b in 0..NNUE_PSQT_BUCKETS {
                dst_psqt[b] = src_psqt[b] - pf[b] + pt[b] - pc[b];
            }
        } else {
            #[cfg(target_arch = "x86_64")]
            if self.use_avx2 {
                // SAFETY: `self.use_avx2` is set via `is_x86_feature_detected!("avx2")`.
                unsafe { avx2::sub_add_avx2(src_acc, src_psqt, dst_acc, dst_psqt, wf, wt, pf, pt) };
                return;
            }
            for i in 0..NNUE_TRANSFORMED_FEATURE_DIMS {
                dst_acc[i] = src_acc[i] - wf[i] + wt[i];
            }
            for b in 0..NNUE_PSQT_BUCKETS {
                dst_psqt[b] = src_psqt[b] - pf[b] + pt[b];
            }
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
    #[cfg(target_arch = "x86_64")]
    let mut weights_packed_4x8 = Vec::new();
    #[cfg(target_arch = "x86_64")]
    if output_dimensions > 1 && input_dimensions % 4 == 0 && output_dimensions % 16 == 0 {
        let chunks = input_dimensions / 4;
        let total_bytes = chunks * output_dimensions * 4;
        let mut flat = vec![0_i8; total_bytes];
        for chunk in 0..chunks {
            for output in 0..output_dimensions {
                let src = output * padded_input_dimensions + chunk * 4;
                let dst = (chunk * output_dimensions + output) * 4;
                flat[dst..dst + 4].copy_from_slice(&weights[src..src + 4]);
            }
        }
        weights_packed_4x8.reserve_exact(total_bytes / 64);
        for block in flat.chunks_exact(64) {
            let mut arr = [0_i8; 64];
            arr.copy_from_slice(block);
            weights_packed_4x8.push(AlignedI8Block(arr));
        }
    }
    Ok(AffineLayer {
        input_dimensions,
        output_dimensions,
        padded_input_dimensions,
        biases,
        weights,
        weights_by_input,
        #[cfg(target_arch = "x86_64")]
        weights_packed_4x8,
    })
}

fn transform_slice_scalar(src: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS], out: &mut [u8]) {
    for (index, &value) in src.iter().enumerate() {
        out[index] = value.clamp(0, 127) as u8;
    }
}

fn forward_layers_scalar(input: &[u8; NNUE_COMBINED_FEATURE_DIMS], layer: &BucketNetwork) -> i32 {
    let mut hidden1_raw = [0_i32; NNUE_HIDDEN1_DIMS];
    affine_forward(input, &layer.hidden1, &mut hidden1_raw);
    let mut hidden1 = [0_u8; NNUE_HIDDEN1_DIMS];
    clipped_relu(&hidden1_raw, &mut hidden1);

    let mut hidden2_raw = [0_i32; NNUE_HIDDEN2_DIMS];
    affine_forward(&hidden1, &layer.hidden2, &mut hidden2_raw);
    let mut hidden2 = [0_u8; NNUE_HIDDEN2_DIMS];
    clipped_relu(&hidden2_raw, &mut hidden2);

    affine_forward_scalar(&hidden2, &layer.output)
}

#[cfg(target_arch = "x86_64")]
mod avx2 {
    use std::arch::x86_64::*;

    use super::{
        BucketNetwork, NNUE_COMBINED_FEATURE_DIMS, NNUE_HIDDEN1_DIMS, NNUE_HIDDEN2_DIMS,
        NNUE_PSQT_BUCKETS, NNUE_TRANSFORMED_FEATURE_DIMS, NNUE_WEIGHT_SCALE_BITS,
    };

    #[repr(C, align(64))]
    struct AlignedInput([u8; NNUE_COMBINED_FEATURE_DIMS]);

    const NNZ_LUT: [[u16; 8]; 256] = {
        let mut table = [[0_u16; 8]; 256];
        let mut mask = 0_usize;
        while mask < 256 {
            let mut count = 0_usize;
            let mut bit = 0_usize;
            while bit < 8 {
                if (mask & (1 << bit)) != 0 {
                    table[mask][count] = bit as u16;
                    count += 1;
                }
                bit += 1;
            }
            mask += 1;
        }
        table
    };

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn add_feature_avx2(
        acc: &mut [i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        psqt: &mut [i32; NNUE_PSQT_BUCKETS],
        w: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        pw: &[i32; NNUE_PSQT_BUCKETS],
    ) {
        let mut i = 0;
        while i < NNUE_TRANSFORMED_FEATURE_DIMS {
            unsafe {
                let a0 = _mm256_load_si256(acc.as_ptr().add(i) as *const __m256i);
                let b0 = _mm256_load_si256(w.as_ptr().add(i) as *const __m256i);
                let a1 = _mm256_load_si256(acc.as_ptr().add(i + 16) as *const __m256i);
                let b1 = _mm256_load_si256(w.as_ptr().add(i + 16) as *const __m256i);
                _mm256_store_si256(
                    acc.as_mut_ptr().add(i) as *mut __m256i,
                    _mm256_add_epi16(a0, b0),
                );
                _mm256_store_si256(
                    acc.as_mut_ptr().add(i + 16) as *mut __m256i,
                    _mm256_add_epi16(a1, b1),
                );
            }
            i += 32;
        }
        unsafe {
            let p = _mm256_load_si256(psqt.as_ptr() as *const __m256i);
            let q = _mm256_load_si256(pw.as_ptr() as *const __m256i);
            _mm256_store_si256(psqt.as_mut_ptr() as *mut __m256i, _mm256_add_epi32(p, q));
        }
    }

    #[target_feature(enable = "avx2")]
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn sub_add_avx2(
        src_acc: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        src_psqt: &[i32; NNUE_PSQT_BUCKETS],
        dst_acc: &mut [i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        dst_psqt: &mut [i32; NNUE_PSQT_BUCKETS],
        wf: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        wt: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        pf: &[i32; NNUE_PSQT_BUCKETS],
        pt: &[i32; NNUE_PSQT_BUCKETS],
    ) {
        let mut i = 0;
        while i < NNUE_TRANSFORMED_FEATURE_DIMS {
            unsafe {
                let s0 = _mm256_load_si256(src_acc.as_ptr().add(i) as *const __m256i);
                let f0 = _mm256_load_si256(wf.as_ptr().add(i) as *const __m256i);
                let t0 = _mm256_load_si256(wt.as_ptr().add(i) as *const __m256i);
                let s1 = _mm256_load_si256(src_acc.as_ptr().add(i + 16) as *const __m256i);
                let f1 = _mm256_load_si256(wf.as_ptr().add(i + 16) as *const __m256i);
                let t1 = _mm256_load_si256(wt.as_ptr().add(i + 16) as *const __m256i);
                _mm256_store_si256(
                    dst_acc.as_mut_ptr().add(i) as *mut __m256i,
                    _mm256_add_epi16(_mm256_sub_epi16(s0, f0), t0),
                );
                _mm256_store_si256(
                    dst_acc.as_mut_ptr().add(i + 16) as *mut __m256i,
                    _mm256_add_epi16(_mm256_sub_epi16(s1, f1), t1),
                );
            }
            i += 32;
        }
        unsafe {
            let s = _mm256_load_si256(src_psqt.as_ptr() as *const __m256i);
            let f = _mm256_load_si256(pf.as_ptr() as *const __m256i);
            let t = _mm256_load_si256(pt.as_ptr() as *const __m256i);
            _mm256_store_si256(
                dst_psqt.as_mut_ptr() as *mut __m256i,
                _mm256_add_epi32(_mm256_sub_epi32(s, f), t),
            );
        }
    }

    #[target_feature(enable = "avx2")]
    #[allow(clippy::too_many_arguments)]
    pub(super) unsafe fn sub_add_sub_avx2(
        src_acc: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        src_psqt: &[i32; NNUE_PSQT_BUCKETS],
        dst_acc: &mut [i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        dst_psqt: &mut [i32; NNUE_PSQT_BUCKETS],
        wf: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        wt: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        wc: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        pf: &[i32; NNUE_PSQT_BUCKETS],
        pt: &[i32; NNUE_PSQT_BUCKETS],
        pc: &[i32; NNUE_PSQT_BUCKETS],
    ) {
        let mut i = 0;
        while i < NNUE_TRANSFORMED_FEATURE_DIMS {
            unsafe {
                let s0 = _mm256_load_si256(src_acc.as_ptr().add(i) as *const __m256i);
                let f0 = _mm256_load_si256(wf.as_ptr().add(i) as *const __m256i);
                let t0 = _mm256_load_si256(wt.as_ptr().add(i) as *const __m256i);
                let c0 = _mm256_load_si256(wc.as_ptr().add(i) as *const __m256i);
                let s1 = _mm256_load_si256(src_acc.as_ptr().add(i + 16) as *const __m256i);
                let f1 = _mm256_load_si256(wf.as_ptr().add(i + 16) as *const __m256i);
                let t1 = _mm256_load_si256(wt.as_ptr().add(i + 16) as *const __m256i);
                let c1 = _mm256_load_si256(wc.as_ptr().add(i + 16) as *const __m256i);
                _mm256_store_si256(
                    dst_acc.as_mut_ptr().add(i) as *mut __m256i,
                    _mm256_sub_epi16(_mm256_add_epi16(_mm256_sub_epi16(s0, f0), t0), c0),
                );
                _mm256_store_si256(
                    dst_acc.as_mut_ptr().add(i + 16) as *mut __m256i,
                    _mm256_sub_epi16(_mm256_add_epi16(_mm256_sub_epi16(s1, f1), t1), c1),
                );
            }
            i += 32;
        }
        unsafe {
            let s = _mm256_load_si256(src_psqt.as_ptr() as *const __m256i);
            let f = _mm256_load_si256(pf.as_ptr() as *const __m256i);
            let t = _mm256_load_si256(pt.as_ptr() as *const __m256i);
            let c = _mm256_load_si256(pc.as_ptr() as *const __m256i);
            _mm256_store_si256(
                dst_psqt.as_mut_ptr() as *mut __m256i,
                _mm256_sub_epi32(_mm256_add_epi32(_mm256_sub_epi32(s, f), t), c),
            );
        }
    }

    #[target_feature(enable = "avx2")]
    pub(super) unsafe fn evaluate_layers_avx2(
        first_acc: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        second_acc: &[i16; NNUE_TRANSFORMED_FEATURE_DIMS],
        layer: &BucketNetwork,
    ) -> i32 {
        let zero = _mm256_setzero_si256();
        let max_val = _mm256_set1_epi8(127);
        let ones16 = _mm256_set1_epi16(1);

        // Fused ClippedReLU transform + branchless LUT non-zero 4-byte chunk extraction.
        let mut input = AlignedInput([0_u8; NNUE_COMBINED_FEATURE_DIMS]);
        let mut nnz_indices = [0_u16; NNUE_COMBINED_FEATURE_DIMS / 4 + 8];
        let mut nnz_count = 0_usize;
        let mut base_vec = _mm_setzero_si128();
        let step_vec = _mm_set1_epi16(8);
        let input_ptr = input.0.as_mut_ptr();
        let nnz_ptr = nnz_indices.as_mut_ptr();

        for (half, src) in [first_acc, second_acc].into_iter().enumerate() {
            let out_base = half * NNUE_TRANSFORMED_FEATURE_DIMS;
            let mut i = 0;
            while i < NNUE_TRANSFORMED_FEATURE_DIMS {
                unsafe {
                    let v0 = _mm256_load_si256(src.as_ptr().add(i) as *const __m256i);
                    let v1 = _mm256_load_si256(src.as_ptr().add(i + 16) as *const __m256i);
                    let packed = _mm256_packus_epi16(v0, v1);
                    let ordered = _mm256_permute4x64_epi64::<0xD8>(packed);
                    let clamped = _mm256_min_epu8(ordered, max_val);
                    _mm256_store_si256(input_ptr.add(out_base + i) as *mut __m256i, clamped);

                    let eq_zero = _mm256_cmpeq_epi32(clamped, zero);
                    let mask =
                        ((!_mm256_movemask_ps(_mm256_castsi256_ps(eq_zero))) & 0xff) as usize;
                    let lut =
                        _mm_loadu_si128(NNZ_LUT.get_unchecked(mask).as_ptr() as *const __m128i);
                    _mm_storeu_si128(
                        nnz_ptr.add(nnz_count) as *mut __m128i,
                        _mm_add_epi16(lut, base_vec),
                    );
                    nnz_count += mask.count_ones() as usize;
                    base_vec = _mm_add_epi16(base_vec, step_vec);
                }
                i += 32;
            }
        }

        // Hidden 1: 1024 u8 -> 16 i32 (2x unrolled, 4 accumulators, 64-byte aligned weights).
        let mut acc0_a =
            unsafe { _mm256_loadu_si256(layer.hidden1.biases.as_ptr() as *const __m256i) };
        let mut acc1_a =
            unsafe { _mm256_loadu_si256(layer.hidden1.biases.as_ptr().add(8) as *const __m256i) };
        let mut acc0_b = zero;
        let mut acc1_b = zero;
        let in_u32_ptr = input.0.as_ptr() as *const u32;
        let w1_ptr = layer.hidden1.weights_packed_4x8.as_ptr() as *const i8;
        let mut idx = 0_usize;
        while idx + 1 < nnz_count {
            unsafe {
                let c0 = *nnz_indices.get_unchecked(idx) as usize;
                let c1 = *nnz_indices.get_unchecked(idx + 1) as usize;
                let in0 = _mm256_set1_epi32(*in_u32_ptr.add(c0) as i32);
                let in1 = _mm256_set1_epi32(*in_u32_ptr.add(c1) as i32);
                let w0_ptr = w1_ptr.add(c0 * NNUE_HIDDEN1_DIMS * 4);
                let w1_ptr_b = w1_ptr.add(c1 * NNUE_HIDDEN1_DIMS * 4);
                let p0_a = _mm256_maddubs_epi16(in0, _mm256_load_si256(w0_ptr as *const __m256i));
                let p1_a =
                    _mm256_maddubs_epi16(in0, _mm256_load_si256(w0_ptr.add(32) as *const __m256i));
                let p0_b = _mm256_maddubs_epi16(in1, _mm256_load_si256(w1_ptr_b as *const __m256i));
                let p1_b = _mm256_maddubs_epi16(
                    in1,
                    _mm256_load_si256(w1_ptr_b.add(32) as *const __m256i),
                );
                acc0_a = _mm256_add_epi32(acc0_a, _mm256_madd_epi16(p0_a, ones16));
                acc1_a = _mm256_add_epi32(acc1_a, _mm256_madd_epi16(p1_a, ones16));
                acc0_b = _mm256_add_epi32(acc0_b, _mm256_madd_epi16(p0_b, ones16));
                acc1_b = _mm256_add_epi32(acc1_b, _mm256_madd_epi16(p1_b, ones16));
            }
            idx += 2;
        }
        if idx < nnz_count {
            unsafe {
                let c0 = *nnz_indices.get_unchecked(idx) as usize;
                let in0 = _mm256_set1_epi32(*in_u32_ptr.add(c0) as i32);
                let w0_ptr = w1_ptr.add(c0 * NNUE_HIDDEN1_DIMS * 4);
                let p0 = _mm256_maddubs_epi16(in0, _mm256_load_si256(w0_ptr as *const __m256i));
                let p1 =
                    _mm256_maddubs_epi16(in0, _mm256_load_si256(w0_ptr.add(32) as *const __m256i));
                acc0_a = _mm256_add_epi32(acc0_a, _mm256_madd_epi16(p0, ones16));
                acc1_a = _mm256_add_epi32(acc1_a, _mm256_madd_epi16(p1, ones16));
            }
        }
        let acc0 = _mm256_add_epi32(acc0_a, acc0_b);
        let acc1 = _mm256_add_epi32(acc1_a, acc1_b);

        // In-register ClippedReLU for hidden1 (16 i32 -> 16 u8 in one __m128i).
        let s0 = _mm256_srai_epi32::<NNUE_WEIGHT_SCALE_BITS>(acc0);
        let s1 = _mm256_srai_epi32::<NNUE_WEIGHT_SCALE_BITS>(acc1);
        let p16 = _mm256_permute4x64_epi64::<0xD8>(_mm256_packs_epi32(s0, s1));
        let hidden1_vec = _mm_min_epu8(
            _mm_packus_epi16(
                _mm256_castsi256_si128(p16),
                _mm256_extracti128_si256::<1>(p16),
            ),
            _mm_set1_epi8(127),
        );

        // Hidden 2: 16 u8 -> 32 i32 (unrolled 4 chunks, 64-byte aligned weights).
        let b2_ptr = layer.hidden2.biases.as_ptr();
        let (mut h2_0, mut h2_1, mut h2_2, mut h2_3) = unsafe {
            (
                _mm256_loadu_si256(b2_ptr as *const __m256i),
                _mm256_loadu_si256(b2_ptr.add(8) as *const __m256i),
                _mm256_loadu_si256(b2_ptr.add(16) as *const __m256i),
                _mm256_loadu_si256(b2_ptr.add(24) as *const __m256i),
            )
        };
        let w2_ptr = layer.hidden2.weights_packed_4x8.as_ptr() as *const i8;
        let h1_chunks = [
            _mm_cvtsi128_si32(hidden1_vec),
            _mm_extract_epi32::<1>(hidden1_vec),
            _mm_extract_epi32::<2>(hidden1_vec),
            _mm_extract_epi32::<3>(hidden1_vec),
        ];
        for (chunk, raw) in h1_chunks.into_iter().enumerate() {
            let in4 = _mm256_set1_epi32(raw);
            let w_off = chunk * NNUE_HIDDEN2_DIMS * 4;
            unsafe {
                let w0 = _mm256_load_si256(w2_ptr.add(w_off) as *const __m256i);
                let w1 = _mm256_load_si256(w2_ptr.add(w_off + 32) as *const __m256i);
                let w2 = _mm256_load_si256(w2_ptr.add(w_off + 64) as *const __m256i);
                let w3 = _mm256_load_si256(w2_ptr.add(w_off + 96) as *const __m256i);
                h2_0 = _mm256_add_epi32(
                    h2_0,
                    _mm256_madd_epi16(_mm256_maddubs_epi16(in4, w0), ones16),
                );
                h2_1 = _mm256_add_epi32(
                    h2_1,
                    _mm256_madd_epi16(_mm256_maddubs_epi16(in4, w1), ones16),
                );
                h2_2 = _mm256_add_epi32(
                    h2_2,
                    _mm256_madd_epi16(_mm256_maddubs_epi16(in4, w2), ones16),
                );
                h2_3 = _mm256_add_epi32(
                    h2_3,
                    _mm256_madd_epi16(_mm256_maddubs_epi16(in4, w3), ones16),
                );
            }
        }

        // In-register ClippedReLU for hidden2 (32 i32 -> 32 u8 in one __m256i).
        let h2_p01 = _mm256_packs_epi32(
            _mm256_srai_epi32::<NNUE_WEIGHT_SCALE_BITS>(h2_0),
            _mm256_srai_epi32::<NNUE_WEIGHT_SCALE_BITS>(h2_1),
        );
        let h2_p23 = _mm256_packs_epi32(
            _mm256_srai_epi32::<NNUE_WEIGHT_SCALE_BITS>(h2_2),
            _mm256_srai_epi32::<NNUE_WEIGHT_SCALE_BITS>(h2_3),
        );
        let h2_packed = _mm256_packus_epi16(h2_p01, h2_p23);
        let perm = _mm256_setr_epi32(0, 4, 1, 5, 2, 6, 3, 7);
        let hidden2_vec = _mm256_min_epu8(_mm256_permutevar8x32_epi32(h2_packed, perm), max_val);

        // Output: 32 u8 -> 1 i32
        unsafe {
            let w32 = _mm256_loadu_si256(layer.output.weights.as_ptr() as *const __m256i);
            let sum32 = _mm256_madd_epi16(_mm256_maddubs_epi16(hidden2_vec, w32), ones16);
            let hi128 = _mm256_extracti128_si256::<1>(sum32);
            let lo128 = _mm256_castsi256_si128(sum32);
            let sum128 = _mm_add_epi32(lo128, hi128);
            let sum64 = _mm_add_epi32(sum128, _mm_shuffle_epi32::<0b01_00_11_10>(sum128));
            let total = _mm_cvtsi128_si32(_mm_add_epi32(
                sum64,
                _mm_shuffle_epi32::<0b00_00_00_01>(sum64),
            ));
            layer.output.biases[0] + total
        }
    }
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

#[inline(always)]
fn bucket_for_position(position: &Position) -> usize {
    let total_pieces = position.occupied_count();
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
        let mut propagated = parent.clone();
        propagated.do_move(mv).unwrap();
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

            let (_, propagated_trace) = network.evaluate(&mut position).unwrap();
            let mut refreshed = Position::from_fen(&position.to_fen()).unwrap();
            let (_, refreshed_trace) = network.evaluate(&mut refreshed).unwrap();

            assert_eq!(
                propagated_trace.raw, refreshed_trace.raw,
                "incremental NNUE mismatch after {move_text}"
            );
        }
    }

    #[test]
    fn lazy_multistep_and_avx2_match_scalar_refresh() {
        let fast = NnueNetwork::default_network().unwrap();
        #[cfg(target_arch = "x86_64")]
        let scalar = {
            let mut net = fast.clone();
            net.use_avx2 = false;
            net
        };
        #[cfg(not(target_arch = "x86_64"))]
        let scalar = fast.clone();

        let mut position = Position::default();
        fast.prepare_position(&mut position);
        for move_text in [
            "h2e2", "h9g7", "h0g2", "i9h9", "e2e6", "e9e8", "e0e1", "b9c7",
        ] {
            let mv = position.parse_uci_move(move_text).unwrap();
            position.do_move(mv).unwrap();
        }
        // Evaluates after 7 lazy moves including a king move without intermediate evals.
        let (fast_score, fast_trace) = fast.evaluate(&mut position).unwrap();
        let mut fresh = Position::from_fen(&position.to_fen()).unwrap();
        let (scalar_score, scalar_trace) = scalar.evaluate(&mut fresh).unwrap();
        assert_eq!(fast_score, scalar_score);
        assert_eq!(fast_trace.psqt, scalar_trace.psqt);
        assert_eq!(fast_trace.positional, scalar_trace.positional);
        assert_eq!(fast_trace.raw, scalar_trace.raw);
    }
}
