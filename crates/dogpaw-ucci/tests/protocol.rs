use std::io::Write;
use std::process::{Command, Stdio};

fn run_protocol(input: &str) -> String {
    let mut child = Command::new(env!("CARGO_BIN_EXE_dogpaw-ucci"))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("spawn dogpaw-ucci");

    child
        .stdin
        .as_mut()
        .expect("stdin")
        .write_all(input.as_bytes())
        .expect("write protocol input");

    let output = child.wait_with_output().expect("wait for protocol process");
    assert!(
        output.status.success(),
        "protocol process failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).expect("utf8 stdout")
}

#[test]
fn ucci_handshake_lists_expected_options() {
    let output = run_protocol("ucci\nisready\nquit\n");
    assert!(output.contains("id name dogpaw-rs"));
    assert!(output.contains("option name Hash type spin"));
    assert!(output.contains("option name Eval File type string"));
    assert!(output.contains("ucciok"));
    assert!(output.contains("readyok"));
}

#[test]
fn bad_position_command_does_not_exit_protocol() {
    let output = run_protocol("position fen bad\nisready\nquit\n");

    assert!(output.contains("info string position failed:"));
    assert!(output.contains("readyok"));
}

#[test]
fn perft_matches_startpos_baseline() {
    let output = run_protocol("position startpos\nperft 2\nquit\n");
    assert!(output.contains("info string perft depth 2 nodes 1920"));
}

#[test]
fn eval_reports_expected_startpos_score() {
    let output = run_protocol("position startpos\neval\nquit\n");
    assert!(output.contains("info string eval score 172"));
    assert!(output.contains("info string nnue bucket 7"));
    assert!(output.contains("raw 1700"));
}

#[test]
fn go_depth_one_reports_bestmove() {
    let output = run_protocol("position startpos\ngo depth 1\nquit\n");
    let bestmove_line = output
        .lines()
        .find(|line| line.starts_with("bestmove "))
        .expect("bestmove line");
    assert_ne!(bestmove_line.trim(), "bestmove 0000");
}

#[test]
fn banmoves_blocks_previous_bestmove() {
    let initial = run_protocol("position startpos\ngo depth 1\nquit\n");
    let first_bestmove = initial
        .lines()
        .find_map(|line| line.strip_prefix("bestmove "))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("initial bestmove")
        .to_string();

    let rerun = run_protocol(&format!(
        "position startpos\nbanmoves {}\ngo depth 1\nquit\n",
        first_bestmove
    ));
    let second_bestmove = rerun
        .lines()
        .find_map(|line| line.strip_prefix("bestmove "))
        .and_then(|rest| rest.split_whitespace().next())
        .expect("bestmove after banmoves");

    assert_ne!(second_bestmove, first_bestmove);
}
