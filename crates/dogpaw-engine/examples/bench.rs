use std::time::Instant;

use dogpaw_engine::{Position, STARTPOS_FEN, SearchLimits, Searcher};

fn main() {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_else(|| "search".to_string());
    let fen = args.next().unwrap_or_else(|| STARTPOS_FEN.to_string());

    match command.as_str() {
        "eval" => {
            let iterations = args
                .next()
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(1);
            bench_eval(&fen, iterations);
        }
        "search" => {
            let depth = args
                .next()
                .and_then(|value| value.parse::<u8>().ok())
                .unwrap_or(4);
            let iterations = args
                .next()
                .and_then(|value| value.parse::<u32>().ok())
                .unwrap_or(1);
            let mode = args.next().unwrap_or_else(|| "cold".to_string());
            bench_search(&fen, depth, iterations, &mode);
        }
        other => {
            eprintln!("unknown command: {other}");
            std::process::exit(2);
        }
    }
}

fn bench_eval(fen: &str, iterations: u32) {
    let searcher = Searcher::new().expect("load default nnue");
    let mut position = Position::from_fen(fen).expect("valid fen");

    let start = Instant::now();
    let mut details = searcher.evaluate(&mut position);
    for _ in 1..iterations {
        details = searcher.evaluate(&mut position);
    }
    let elapsed = start.elapsed();

    println!("mode=eval");
    println!("fen={fen}");
    println!("iterations={iterations}");
    println!("score={}", details.final_score);
    println!("white_perspective={}", details.white_perspective);
    println!("time_ms={}", elapsed.as_millis());
    println!(
        "time_per_iter_ns={}",
        elapsed.as_nanos() / iterations as u128
    );
}

fn bench_search(fen: &str, depth: u8, iterations: u32, mode: &str) {
    let threads = std::env::var("BENCH_THREADS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(1);
    let mut report = {
        let mut searcher = Searcher::new().expect("load default nnue");
        if threads > 1 {
            searcher
                .set_option("Threads", &threads.to_string())
                .expect("set threads");
        }
        let position = Position::from_fen(fen).expect("valid fen");
        searcher.search(
            &position,
            SearchLimits {
                depth: Some(depth),
                ..SearchLimits::default()
            },
            None,
        )
    };
    let start = Instant::now();
    match mode {
        "warm" => {
            let mut searcher = Searcher::new().expect("load default nnue");
            if threads > 1 {
                searcher
                    .set_option("Threads", &threads.to_string())
                    .expect("set threads");
            }
            for _ in 0..iterations {
                let position = Position::from_fen(fen).expect("valid fen");
                report = searcher.search(
                    &position,
                    SearchLimits {
                        depth: Some(depth),
                        ..SearchLimits::default()
                    },
                    None,
                );
            }
        }
        _ => {
            for _ in 0..iterations {
                let mut searcher = Searcher::new().expect("load default nnue");
                if threads > 1 {
                    searcher
                        .set_option("Threads", &threads.to_string())
                        .expect("set threads");
                }
                let position = Position::from_fen(fen).expect("valid fen");
                report = searcher.search(
                    &position,
                    SearchLimits {
                        depth: Some(depth),
                        ..SearchLimits::default()
                    },
                    None,
                );
            }
        }
    }
    let elapsed = start.elapsed();

    println!("mode=search");
    println!("fen={fen}");
    println!("depth={depth}");
    println!("iterations={iterations}");
    println!("search_mode={mode}");
    println!("threads={threads}");
    println!("bestmove={}", report.best_move.uci());
    println!("score={}", report.score);
    println!("nodes={}", report.nodes);
    println!("nps={}", report.nps);
    println!("time_ms={}", elapsed.as_millis());
    println!(
        "time_per_iter_ms={}",
        elapsed.as_millis() / iterations as u128
    );
    println!(
        "pv={}",
        report
            .pv
            .iter()
            .map(|mv| mv.uci())
            .collect::<Vec<_>>()
            .join(" ")
    );
}
