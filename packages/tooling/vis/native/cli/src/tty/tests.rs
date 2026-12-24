use std::io::Cursor;

use super::backend::parse_cursor_report;
use super::confirm::{ask_plain, parse_answer, Answer};
use super::decide_live;

#[test]
fn live_output_needs_a_terminal_a_capable_term_and_no_ci() {
    assert!(decide_live(true, Some("xterm-256color"), None));
    assert!(decide_live(true, None, None), "Windows has no TERM");
    assert!(decide_live(true, Some("xterm"), Some("")), "an empty CI is not CI");
    assert!(!decide_live(false, Some("xterm"), None));
    assert!(!decide_live(true, Some("dumb"), None));
    assert!(!decide_live(true, Some("xterm"), Some("true")));
}

#[test]
fn answers_follow_the_node_prompts() {
    for yes in ["y", "Y", "yes", "YES", " yes ", "\tYes\t", "\u{feff}y"] {
        assert!(parse_answer(yes, false), "{yes:?}");
    }

    for no in ["n", "no", "yeah", "ye", "yy", "1", "true", "\u{85}y"] {
        assert!(!parse_answer(no, true), "{no:?}");
    }

    assert!(!parse_answer("", false));
    assert!(!parse_answer("   ", false));
    assert!(parse_answer("", true));
    assert!(parse_answer("  ", true));
}

fn plain(input: &str, default_yes: bool) -> (Answer, String) {
    let mut out = Vec::new();
    let answer =
        ask_plain("Continue? (y/N) ", default_yes, &mut out, &mut Cursor::new(input.as_bytes().to_vec())).unwrap();

    (answer, String::from_utf8(out).unwrap())
}

#[test]
fn the_plain_prompt_writes_the_question_without_a_newline_and_reads_one_line() {
    assert_eq!(plain("yes\n", false), (Answer::Yes, "Continue? (y/N) ".to_owned()));
    assert_eq!(plain("y\r\n", false).0, Answer::Yes);
    assert_eq!(plain("\n", false).0, Answer::No);
    assert_eq!(plain("\n", true).0, Answer::Yes);
    assert_eq!(plain("n\n", true).0, Answer::No);
    assert_eq!(plain("maybe\n", true).0, Answer::No);
    assert_eq!(plain("y\nn\n", false).0, Answer::Yes, "only the first line is read");
}

#[test]
fn the_plain_prompt_never_answers_at_end_of_input() {
    assert_eq!(plain("", false).0, Answer::Eof);
    assert_eq!(plain("", true).0, Answer::Eof);
    assert_eq!(plain("y", false).0, Answer::Eof, "a last line without its newline is not an answer");
}

#[test]
fn the_cursor_report_is_read_as_zero_based_column_and_row() {
    assert_eq!(parse_cursor_report(b"\x1b[5;12R"), Some((11, 4)));
    assert_eq!(parse_cursor_report(b"\x1b[1;1R"), Some((0, 0)));
    assert_eq!(
        parse_cursor_report(b"typed\x1b[24;80R"),
        Some((79, 23)),
        "typed-ahead bytes before the report are skipped"
    );
    assert_eq!(parse_cursor_report(b"\x1b[3;4R\x1b[7;8R"), Some((7, 6)), "the last report wins");
    assert_eq!(parse_cursor_report(b"\x1b[0;0R"), None);
    assert_eq!(parse_cursor_report(b"\x1b[;R"), None);
    assert_eq!(parse_cursor_report(b"\x1b[5R"), None);
    assert_eq!(parse_cursor_report(b"R"), None);
    assert_eq!(parse_cursor_report(b""), None);
}
