use std::io::{self, BufRead, Write};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use anyhow::{Context, Result};
use dogpaw_engine::{
    Color, MATE, MATE_SCORE, Move, OptionKind, Options, Position, STARTPOS_FEN, SearchLimits,
    SearchReport, SearchStopper, Searcher, warmup_attack_tables,
};

static OUTPUT_LOCK: OnceLock<Mutex<()>> = OnceLock::new();

macro_rules! send_line {
    ($fmt:literal $(, $args:expr )* $(,)?) => {{
        let _guard = OUTPUT_LOCK.get_or_init(|| Mutex::new(())).lock().unwrap();
        let mut stdout = io::stdout().lock();
        writeln!(stdout, $fmt $(, $args )*).expect("stdout write");
        stdout.flush().expect("stdout flush");
    }};
}

fn main() -> Result<()> {
    let mut protocol = Protocol::new()?;
    let stdin = io::stdin();
    for line in stdin.lock().lines() {
        let line = line?;
        if protocol.handle_line(&line)? {
            break;
        }
    }
    protocol.stop_active_search();
    Ok(())
}

struct ActiveSearch {
    stopper: SearchStopper,
    handle: JoinHandle<()>,
}

struct Protocol {
    searcher: Arc<Mutex<Searcher>>,
    position: Position,
    banned_moves: Vec<Move>,
    active: Option<ActiveSearch>,
}

impl Protocol {
    fn new() -> Result<Self> {
        warmup_attack_tables();
        Ok(Self {
            searcher: Arc::new(Mutex::new(Searcher::new().context("load default nnue")?)),
            position: Position::default(),
            banned_moves: Vec::new(),
            active: None,
        })
    }

    fn handle_line(&mut self, line: &str) -> Result<bool> {
        let tokens: Vec<_> = line.split_whitespace().collect();
        if tokens.is_empty() {
            return Ok(false);
        }

        match tokens[0] {
            "quit" | "exit" => return Ok(true),
            "ucci" => self.ucci(),
            "isready" => send_line!("readyok"),
            "setoption" => {
                if let Err(err) = self.setoption(&tokens[1..]) {
                    send_line!("info string setoption failed: {err}");
                }
            }
            "position" => {
                if let Err(err) = self.position_cmd(&tokens[1..]) {
                    send_line!("info string position failed: {err}");
                }
            }
            "banmoves" => {
                if let Err(err) = self.banmoves(&tokens[1..]) {
                    send_line!("info string banmoves failed: {err}");
                }
            }
            "go" => {
                if let Err(err) = self.go(&tokens[1..]) {
                    send_line!("info string go failed: {err}");
                }
            }
            "stop" => self.stop_active_search(),
            "ponderhit" => send_line!("info string ponder is not supported"),
            "perft" => self.perft(&tokens[1..])?,
            "eval" => self.eval()?,
            other => send_line!("info string unknown command {other}"),
        }

        Ok(false)
    }

    fn ucci(&self) {
        send_line!("id name dogpaw-rs");
        send_line!("id author gle");
        for option in Options::definitions() {
            match option.kind {
                OptionKind::Spin => send_line!(
                    "option name {} type spin default {} min {} max {}",
                    option.name,
                    option.default_value.as_deref().unwrap_or("0"),
                    option.min.unwrap_or(0),
                    option.max.unwrap_or(0),
                ),
                OptionKind::Check => send_line!(
                    "option name {} type check default {}",
                    option.name,
                    option.default_value.as_deref().unwrap_or("false"),
                ),
                OptionKind::Button => {
                    send_line!("option name {} type button", option.name);
                }
                OptionKind::String => send_line!(
                    "option name {} type string default {}",
                    option.name,
                    option.default_value.as_deref().unwrap_or("<empty>"),
                ),
            }
        }
        send_line!("ucciok");
    }

    fn setoption(&mut self, args: &[&str]) -> Result<()> {
        self.stop_active_search();
        let name_index = args.iter().position(|value| *value == "name");
        let value_index = args.iter().position(|value| *value == "value");
        let Some(name_index) = name_index else {
            send_line!("info string setoption missing name");
            return Ok(());
        };

        let name_tokens = if let Some(value_index) = value_index {
            &args[name_index + 1..value_index]
        } else {
            &args[name_index + 1..]
        };
        let name = name_tokens.join(" ");
        let value = value_index
            .map(|index| args[index + 1..].join(" "))
            .unwrap_or_default();
        match self
            .searcher
            .lock()
            .expect("searcher lock")
            .set_option(&name, &value)
        {
            Ok(()) => {}
            Err(err) => send_line!("info string setoption failed: {err}"),
        }
        Ok(())
    }

    fn position_cmd(&mut self, args: &[&str]) -> Result<()> {
        self.stop_active_search();
        self.banned_moves.clear();
        if args.is_empty() {
            self.position = Position::default();
            return Ok(());
        }

        let (mut position, move_tokens) = match args[0] {
            "startpos" => {
                let position = Position::from_fen(STARTPOS_FEN)?;
                let moves_index = args.iter().position(|value| *value == "moves");
                let move_tokens = moves_index.map(|index| &args[index + 1..]).unwrap_or(&[]);
                (position, move_tokens)
            }
            "fen" => {
                let moves_index = args.iter().position(|value| *value == "moves");
                let fen_tokens = moves_index
                    .map(|index| &args[1..index])
                    .unwrap_or(&args[1..]);
                let position = Position::from_fen(&fen_tokens.join(" "))?;
                let move_tokens = moves_index.map(|index| &args[index + 1..]).unwrap_or(&[]);
                (position, move_tokens)
            }
            other => {
                send_line!("info string unknown position source {other}");
                return Ok(());
            }
        };

        position.apply_uci_moves(move_tokens.iter().copied())?;
        self.position = position;
        Ok(())
    }

    fn banmoves(&mut self, args: &[&str]) -> Result<()> {
        self.stop_active_search();
        self.banned_moves.clear();
        for mv in args {
            let parsed = self.position.parse_uci_move(mv)?;
            self.banned_moves.push(parsed);
        }
        Ok(())
    }

    fn go(&mut self, args: &[&str]) -> Result<()> {
        self.stop_active_search();
        let position = self.position.clone();
        let limits = parse_go_args(args, position.side_to_move(), self.banned_moves.clone())?;
        let searcher = Arc::clone(&self.searcher);
        let stopper = SearchStopper::default();
        let stopper_for_thread = stopper.clone();
        let handle = thread::spawn(move || {
            let reporter = make_reporter();
            let mut limits = limits;
            limits.reporter = Some(reporter);
            let report = searcher.lock().expect("searcher lock").search(
                &position,
                limits,
                Some(stopper_for_thread),
            );
            if report.best_move.is_none() {
                send_line!("bestmove 0000");
            } else if report.ponder_move.is_none() {
                send_line!("bestmove {}", report.best_move.uci());
            } else {
                send_line!(
                    "bestmove {} ponder {}",
                    report.best_move.uci(),
                    report.ponder_move.uci()
                );
            }
        });

        self.active = Some(ActiveSearch { stopper, handle });
        Ok(())
    }

    fn perft(&mut self, args: &[&str]) -> Result<()> {
        self.stop_active_search();
        let depth = args
            .first()
            .and_then(|value| value.parse::<u8>().ok())
            .unwrap_or(1);
        let nodes = self.position.perft(depth);
        send_line!("info string perft depth {} nodes {}", depth, nodes);
        Ok(())
    }

    fn eval(&mut self) -> Result<()> {
        self.stop_active_search();
        let searcher = self.searcher.lock().expect("searcher lock");
        let details = searcher.evaluate(&mut self.position);
        match searcher.evaluate_trace(&mut self.position) {
            Ok((_, trace)) => {
                send_line!("info string eval side_to_move {:?}", details.side_to_move);
                send_line!("info string eval score {}", details.final_score);
                send_line!(
                    "info string eval white_perspective {}",
                    details.white_perspective
                );
                send_line!(
                    "info string nnue bucket {} psqt {} positional {} raw {} file {}",
                    trace.bucket,
                    trace.psqt,
                    trace.positional,
                    trace.raw,
                    trace.file
                );
            }
            Err(err) => send_line!("info string eval error {}", err),
        }
        Ok(())
    }

    fn stop_active_search(&mut self) {
        if let Some(active) = self.active.take() {
            active.stopper.stop();
            let _ = active.handle.join();
        }
    }
}

fn parse_go_args(args: &[&str], side: Color, banned_moves: Vec<Move>) -> Result<SearchLimits> {
    let mut limits = SearchLimits {
        ban_moves: banned_moves,
        ..SearchLimits::default()
    };
    let mut index = 0;
    while index < args.len() {
        match args[index] {
            "depth" if index + 1 < args.len() => {
                limits.depth = Some(args[index + 1].parse()?);
                index += 2;
            }
            "nodes" if index + 1 < args.len() => {
                limits.nodes = Some(args[index + 1].parse()?);
                index += 2;
            }
            "movetime" if index + 1 < args.len() => {
                limits.move_time = Some(Duration::from_millis(args[index + 1].parse()?));
                index += 2;
            }
            "wtime" if index + 1 < args.len() => {
                limits.white_time = Some(Duration::from_millis(args[index + 1].parse()?));
                index += 2;
            }
            "btime" if index + 1 < args.len() => {
                limits.black_time = Some(Duration::from_millis(args[index + 1].parse()?));
                index += 2;
            }
            "winc" if index + 1 < args.len() => {
                limits.white_inc = Some(Duration::from_millis(args[index + 1].parse()?));
                index += 2;
            }
            "binc" if index + 1 < args.len() => {
                limits.black_inc = Some(Duration::from_millis(args[index + 1].parse()?));
                index += 2;
            }
            "time" if index + 1 < args.len() => {
                let time = Some(Duration::from_millis(args[index + 1].parse()?));
                match side {
                    Color::White => limits.white_time = time,
                    Color::Black => limits.black_time = time,
                }
                index += 2;
            }
            "increment" | "inc" if index + 1 < args.len() => {
                let increment = Some(Duration::from_millis(args[index + 1].parse()?));
                match side {
                    Color::White => limits.white_inc = increment,
                    Color::Black => limits.black_inc = increment,
                }
                index += 2;
            }
            "movestogo" if index + 1 < args.len() => {
                limits.moves_to_go = Some(args[index + 1].parse()?);
                index += 2;
            }
            "infinite" => {
                limits.infinite = true;
                index += 1;
            }
            "ponder" => {
                index += 1;
            }
            _ => {
                index += 1;
            }
        }
    }

    let side_time = match side {
        Color::White => limits.white_time,
        Color::Black => limits.black_time,
    };
    if limits.depth.is_none()
        && limits.nodes.is_none()
        && limits.move_time.is_none()
        && !limits.infinite
        && !limits.ponder
        && side_time.is_none()
    {
        limits.depth = Some(6);
    }
    Ok(limits)
}

fn make_reporter() -> dogpaw_engine::search::Reporter {
    Arc::new(|report: SearchReport| {
        let pv = report
            .pv
            .iter()
            .map(|mv| mv.uci())
            .collect::<Vec<_>>()
            .join(" ");
        let score = format_score(report.score);
        send_line!(
            "info depth {} seldepth {} multipv {} score {} nodes {} nps {} hashfull {} tthits {} qnodes {} betacuts {} time {} pv {}",
            report.depth,
            report.seldepth,
            report.pv_index,
            score,
            report.nodes,
            report.nps,
            report.hashfull,
            report.tthits,
            report.qnodes,
            report.beta_cuts,
            report.time.as_millis(),
            pv
        );
    })
}

fn format_score(score: i32) -> String {
    if score > MATE_SCORE {
        let plies = (MATE - score).max(1);
        format!("mate {}", (plies + 1) / 2)
    } else if score < -MATE_SCORE {
        let plies = (MATE + score).max(1);
        format!("mate -{}", (plies + 1) / 2)
    } else {
        format!("cp {score}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_go_args_understands_clock_controls() {
        let limits = parse_go_args(
            &[
                "wtime",
                "120000",
                "btime",
                "90000",
                "winc",
                "1000",
                "binc",
                "500",
                "movestogo",
                "18",
            ],
            Color::White,
            Vec::new(),
        )
        .unwrap();

        assert_eq!(limits.white_time, Some(Duration::from_secs(120)));
        assert_eq!(limits.black_time, Some(Duration::from_secs(90)));
        assert_eq!(limits.white_inc, Some(Duration::from_secs(1)));
        assert_eq!(limits.black_inc, Some(Duration::from_millis(500)));
        assert_eq!(limits.moves_to_go, Some(18));
    }

    #[test]
    fn parse_go_args_understands_ucci_clock_controls() {
        let limits = parse_go_args(
            &["time", "120000", "increment", "1000"],
            Color::Black,
            Vec::new(),
        )
        .unwrap();

        assert_eq!(limits.black_time, Some(Duration::from_secs(120)));
        assert_eq!(limits.black_inc, Some(Duration::from_secs(1)));
        assert_eq!(limits.depth, None);
    }

    #[test]
    fn parse_go_args_understands_infinite_and_nodes() {
        let limits = parse_go_args(
            &["infinite", "ponder", "nodes", "50000"],
            Color::White,
            Vec::new(),
        )
        .unwrap();

        assert!(limits.infinite);
        assert!(!limits.ponder);
        assert_eq!(limits.nodes, Some(50_000));
        assert_eq!(limits.depth, None);
    }

    #[test]
    fn parse_go_args_defaults_to_depth_six_without_limits() {
        let limits = parse_go_args(&[], Color::White, Vec::new()).unwrap();
        assert_eq!(limits.depth, Some(6));
    }
}
