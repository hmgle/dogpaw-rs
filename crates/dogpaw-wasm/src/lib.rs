#[cfg(not(target_arch = "wasm32"))]
pub struct WasmEngine;

#[cfg(target_arch = "wasm32")]
mod wasm {
    use dogpaw_engine::{
        Move, Piece, Position, RepetitionResult, STARTPOS_FEN, SearchLimits, SearchPosition,
        Searcher, Square,
    };
    use js_sys::{Array, Object, Promise, Reflect, Uint16Array};
    use wasm_bindgen::prelude::*;

    #[wasm_bindgen]
    pub struct WasmEngine {
        searcher: Searcher,
        position: Position,
    }

    #[wasm_bindgen]
    impl WasmEngine {
        #[wasm_bindgen(constructor)]
        pub fn new() -> Self {
            Self {
                searcher: Searcher::without_default_network(),
                position: Position::default(),
            }
        }

        #[wasm_bindgen]
        pub fn new_game(&mut self, fen: Option<String>) -> Result<(), JsValue> {
            self.position = Position::from_fen(fen.as_deref().unwrap_or(STARTPOS_FEN))
                .map_err(|err| JsValue::from_str(&err.to_string()))?;
            Ok(())
        }

        #[wasm_bindgen]
        pub fn set_position(&mut self, fen: String, moves: Array) -> Result<(), JsValue> {
            let mut position =
                Position::from_fen(&fen).map_err(|err| JsValue::from_str(&err.to_string()))?;
            let move_vec = moves
                .iter()
                .filter_map(|value| value.as_string())
                .collect::<Vec<_>>();
            position
                .apply_uci_moves(move_vec.iter())
                .map_err(|err| JsValue::from_str(&err.to_string()))?;
            self.position = position;
            Ok(())
        }

        #[wasm_bindgen]
        pub fn legal_moves(&self, from_sq: Option<u8>) -> Uint16Array {
            let mut moves = self.position.legal_moves();
            if let Some(from_sq) = from_sq {
                moves.retain(|mv| mv.from().0 == from_sq);
            }
            let raws = moves.into_iter().map(Move::raw).collect::<Vec<_>>();
            Uint16Array::from(raws.as_slice())
        }

        #[wasm_bindgen]
        pub fn play_move(&mut self, raw_move: u16) -> Result<bool, JsValue> {
            let mv = Move::from_raw(raw_move);
            if !self
                .position
                .legal_moves()
                .iter()
                .any(|candidate| *candidate == mv)
            {
                return Ok(false);
            }
            self.position
                .do_move(mv)
                .map_err(|err| JsValue::from_str(&err.to_string()))?;
            Ok(true)
        }

        #[wasm_bindgen]
        pub fn undo_move(&mut self) -> bool {
            self.position.undo_move().is_some()
        }

        #[wasm_bindgen]
        pub fn search(&mut self, depth: Option<u8>, movetime_ms: Option<u32>) -> Promise {
            let report = self.searcher.search(
                &self.position,
                SearchLimits {
                    depth,
                    move_time: movetime_ms
                        .map(|value| std::time::Duration::from_millis(value as u64)),
                    ..SearchLimits::default()
                },
                None,
            );
            Promise::resolve(&search_report_to_js(&report))
        }

        #[wasm_bindgen]
        pub fn analyze(&mut self) -> JsValue {
            let root = Object::new();
            let details = self.searcher.evaluate(&mut self.position);
            set_prop(
                &root,
                "sideToMove",
                JsValue::from_str(match details.side_to_move {
                    dogpaw_engine::Color::White => "white",
                    dogpaw_engine::Color::Black => "black",
                }),
            );
            set_prop(
                &root,
                "score",
                JsValue::from_f64(details.final_score as f64),
            );
            set_prop(
                &root,
                "whitePerspective",
                JsValue::from_f64(details.white_perspective as f64),
            );
            if let Some(error) = details.error {
                set_prop(&root, "error", JsValue::from_str(&error));
            }
            match self.searcher.evaluate_trace(&mut self.position) {
                Ok((_, trace)) => set_prop(&root, "nnue", nnue_trace_to_js(&trace)),
                Err(err) => set_prop(&root, "nnueError", JsValue::from_str(&err.to_string())),
            }
            set_prop(
                &root,
                "legalMoves",
                JsValue::from_f64(self.position.legal_moves().len() as f64),
            );
            set_prop(
                &root,
                "inCheck",
                JsValue::from_bool(self.position.is_in_check(self.position.side_to_move())),
            );
            root.into()
        }

        #[wasm_bindgen]
        pub fn load_nnue(&mut self, bytes: Vec<u8>) -> Result<(), JsValue> {
            self.searcher
                .load_nnue_from_bytes("uploaded.nnue", "uploaded.nnue", &bytes)
                .map_err(|err| JsValue::from_str(&err.to_string()))
        }

        #[wasm_bindgen]
        pub fn engine_status(&self) -> JsValue {
            let status = self.searcher.nnue_status();
            let root = Object::new();
            set_prop(&root, "loaded", JsValue::from_bool(status.loaded));
            set_prop(
                &root,
                "configuredFile",
                JsValue::from_str(&status.configured_file),
            );
            set_prop(&root, "loadedFile", JsValue::from_str(&status.loaded_file));
            set_prop(
                &root,
                "defaultFile",
                JsValue::from_str(&status.default_file),
            );
            set_prop(&root, "description", JsValue::from_str(&status.description));
            if let Some(error) = status.error {
                set_prop(&root, "error", JsValue::from_str(&error));
            }
            root.into()
        }

        #[wasm_bindgen]
        pub fn position(&self) -> JsValue {
            snapshot_to_js(&self.position.snapshot(), &self.position.to_fen())
        }
    }

    fn search_report_to_js(report: &dogpaw_engine::SearchReport) -> JsValue {
        let root = Object::new();
        set_prop(
            &root,
            "bestMove",
            JsValue::from_f64(report.best_move.raw() as f64),
        );
        set_prop(
            &root,
            "bestMoveUci",
            JsValue::from_str(&report.best_move.uci()),
        );
        set_prop(
            &root,
            "ponderMove",
            JsValue::from_f64(report.ponder_move.raw() as f64),
        );
        set_prop(
            &root,
            "ponderMoveUci",
            JsValue::from_str(&report.ponder_move.uci()),
        );
        set_prop(&root, "score", JsValue::from_f64(report.score as f64));
        set_prop(&root, "depth", JsValue::from_f64(report.depth as f64));
        set_prop(&root, "selDepth", JsValue::from_f64(report.seldepth as f64));
        set_prop(&root, "nodes", JsValue::from_f64(report.nodes as f64));
        set_prop(&root, "nps", JsValue::from_f64(report.nps as f64));
        set_prop(&root, "hashfull", JsValue::from_f64(report.hashfull as f64));
        set_prop(&root, "ttHits", JsValue::from_f64(report.tthits as f64));
        set_prop(&root, "qNodes", JsValue::from_f64(report.qnodes as f64));
        set_prop(
            &root,
            "betaCuts",
            JsValue::from_f64(report.beta_cuts as f64),
        );
        set_prop(
            &root,
            "timeMs",
            JsValue::from_f64(report.time.as_millis() as f64),
        );
        let pv = Array::new();
        for mv in &report.pv {
            pv.push(&JsValue::from_f64(mv.raw() as f64));
        }
        set_prop(&root, "pv", pv.into());
        root.into()
    }

    fn nnue_trace_to_js(trace: &dogpaw_engine::NnueTrace) -> JsValue {
        let root = Object::new();
        set_prop(&root, "bucket", JsValue::from_f64(trace.bucket as f64));
        set_prop(&root, "psqt", JsValue::from_f64(trace.psqt as f64));
        set_prop(
            &root,
            "positional",
            JsValue::from_f64(trace.positional as f64),
        );
        set_prop(&root, "raw", JsValue::from_f64(trace.raw as f64));
        set_prop(
            &root,
            "whitePerspective",
            JsValue::from_f64(trace.white_perspective as f64),
        );
        set_prop(&root, "final", JsValue::from_f64(trace.final_score as f64));
        set_prop(&root, "file", JsValue::from_str(&trace.file));
        set_prop(&root, "description", JsValue::from_str(&trace.description));
        root.into()
    }

    fn snapshot_to_js(snapshot: &SearchPosition, fen: &str) -> JsValue {
        let root = Object::new();
        set_prop(&root, "fen", JsValue::from_str(fen));
        set_prop(&root, "sideToMove", color_to_js(snapshot.side_to_move));
        set_prop(&root, "inCheck", JsValue::from_bool(snapshot.in_check));
        set_prop(&root, "gameOver", JsValue::from_bool(snapshot.game_over));
        set_prop(
            &root,
            "gameResult",
            repetition_result_to_js(snapshot.game_result),
        );
        set_prop(
            &root,
            "lastMoveFrom",
            square_option_to_js(snapshot.last_move_from),
        );
        set_prop(
            &root,
            "lastMoveTo",
            square_option_to_js(snapshot.last_move_to),
        );
        set_prop(&root, "board", board_to_js(&snapshot.board));
        root.into()
    }

    fn board_to_js(board: &[Option<Piece>; 90]) -> JsValue {
        let cells = Array::new();
        for cell in board {
            match cell {
                Some(piece) => cells.push(&JsValue::from_str(&piece.fen().to_string())),
                None => cells.push(&JsValue::NULL),
            };
        }
        cells.into()
    }

    fn color_to_js(color: dogpaw_engine::Color) -> JsValue {
        JsValue::from_str(match color {
            dogpaw_engine::Color::White => "white",
            dogpaw_engine::Color::Black => "black",
        })
    }

    fn repetition_result_to_js(result: RepetitionResult) -> JsValue {
        JsValue::from_str(match result {
            RepetitionResult::None => "none",
            RepetitionResult::Draw => "draw",
            RepetitionResult::Win => "win",
            RepetitionResult::Lose => "lose",
        })
    }

    fn square_option_to_js(square: Option<Square>) -> JsValue {
        match square {
            Some(square) => JsValue::from_f64(square.0 as f64),
            None => JsValue::NULL,
        }
    }

    fn set_prop(object: &Object, key: &str, value: JsValue) {
        Reflect::set(object, &JsValue::from_str(key), &value).expect("property set");
    }
}

#[cfg(target_arch = "wasm32")]
pub use wasm::WasmEngine;
