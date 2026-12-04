//! Runs the built binary the way it is meant to be used, `payments-engine <file>`, against
//! the inputs in `tests/data`. Each `<name>.expected.csv` is compared regardless of row order.

// Tests may take panicking shortcuts: a panic here is a failed test.
#![allow(clippy::expect_used, clippy::unwrap_used)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn data(file_name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/data")
        .join(file_name)
}

fn run(args: &[PathBuf]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_payments-engine"))
        .args(args)
        .output()
        .expect("binary should start")
}

/// Runs `<input>.csv`, checks stdout against `<expected>.expected.csv` and returns the output.
fn assert_accounts(input: &str, expected: &str) -> Output {
    let output = run(&[data(&format!("{input}.csv"))]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    let expected_csv = fs::read_to_string(data(&format!("{expected}.expected.csv"))).unwrap();
    assert_eq!(
        header_and_sorted_rows(&stdout(&output)),
        header_and_sorted_rows(&expected_csv)
    );
    output
}

/// Runs `<input>.csv` and checks it fails with `exit_code`, no output and `message` on stderr.
fn assert_failure(input: &str, exit_code: i32, message: &str) {
    let output = run(&[data(&format!("{input}.csv"))]);
    assert_eq!(output.status.code(), Some(exit_code));
    assert_eq!(stdout(&output), "");
    assert!(
        stderr(&output).contains(message),
        "stderr: {}",
        stderr(&output)
    );
}

fn header_and_sorted_rows(csv: &str) -> (String, Vec<String>) {
    let mut lines = csv.lines().map(str::to_owned);
    let header = lines.next().unwrap_or_default();
    let mut rows: Vec<String> = lines.collect();
    rows.sort();
    (header, rows)
}

fn warning_count(output: &Output) -> usize {
    let warnings = stderr(output);
    warnings
        .lines()
        .filter(|line| line.starts_with("warning: row "))
        .count()
}

fn stdout(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).unwrap()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

// Business rules.

#[test]
fn deposits_and_withdrawals_with_a_failed_withdrawal() {
    let output = assert_accounts("basic", "basic");
    assert_eq!(warning_count(&output), 1);
}

#[test]
fn dispute_resolve_and_chargeback() {
    let output = assert_accounts("disputes", "disputes");
    assert_eq!(warning_count(&output), 3);
}

#[test]
fn locked_account_accepts_deposits_and_disputes_but_not_withdrawals() {
    assert_accounts("locked_account", "locked_account");
}

#[test]
fn disputed_funds_already_spent_leave_negative_balances() {
    assert_accounts("negative_balance", "negative_balance");
}

#[test]
fn reused_ids_wrong_clients_and_repeat_disputes_are_ignored() {
    let output = assert_accounts("duplicates_and_wrong_client", "duplicates_and_wrong_client");
    assert_eq!(warning_count(&output), 6);
}

#[test]
fn refused_transactions_still_create_clients_but_malformed_rows_do_not() {
    assert_accounts(
        "rejected_rows_create_clients",
        "rejected_rows_create_clients",
    );
}

#[test]
fn extreme_ids_and_amounts() {
    let output = assert_accounts("bounds", "bounds");
    assert_eq!(warning_count(&output), 2);
}

// Input format.

#[test]
fn malformed_rows_are_skipped_with_one_warning_each() {
    let output = assert_accounts("malformed_rows", "malformed_rows");
    assert_eq!(warning_count(&output), 16);
}

#[test]
fn trailing_zeros_do_not_count_as_decimal_places() {
    let output = assert_accounts("trailing_zeros", "trailing_zeros");
    assert_eq!(warning_count(&output), 1);
}

#[test]
fn whitespace_around_fields() {
    assert_accounts("whitespace", "whitespace");
}

#[test]
fn quoted_fields() {
    assert_accounts("quoted_fields", "quoted_fields");
}

#[test]
fn columns_in_any_order() {
    assert_accounts("reordered_columns", "basic");
}

#[test]
fn windows_line_endings() {
    assert_accounts("line_endings_crlf", "basic");
}

#[test]
fn carriage_return_line_endings() {
    assert_accounts("line_endings_cr", "basic");
}

#[test]
fn no_newline_at_the_end() {
    assert_accounts("no_trailing_newline", "basic");
}

#[test]
fn blank_lines_between_rows() {
    assert_accounts("blank_lines", "basic");
}

#[test]
fn utf8_byte_order_mark() {
    assert_accounts("utf8_bom", "basic");
}

#[test]
fn warnings_name_the_same_row_whatever_the_line_endings_or_blank_lines() {
    for input in [
        "basic",
        "line_endings_crlf",
        "line_endings_cr",
        "no_trailing_newline",
        "utf8_bom",
        "blank_lines",
    ] {
        let output = assert_accounts(input, "basic");
        assert_eq!(
            stderr(&output),
            "warning: row 5: insufficient available funds\n",
            "{input}"
        );
    }
}

#[test]
fn row_that_is_not_utf8_is_skipped() {
    let output = assert_accounts("latin1_row", "basic");
    assert_eq!(warning_count(&output), 2);
}

#[test]
fn empty_file_gives_just_the_header() {
    assert_accounts("empty", "no_transactions");
}

#[test]
fn header_only_gives_just_the_header() {
    assert_accounts("header_only", "no_transactions");
}

// Failures.

#[test]
fn utf16_input_is_refused() {
    assert_failure("utf16le_bom", 1, "UTF-16");
    assert_failure("utf16be_bom", 1, "UTF-16");
}

#[test]
fn input_without_a_header_is_refused() {
    assert_failure("no_header", 1, "header has no `type` column");
}

#[test]
fn header_that_repeats_a_column_is_refused() {
    assert_failure(
        "duplicate_column",
        1,
        "header has more than one `amount` column",
    );
}

#[test]
fn missing_file_is_refused() {
    assert_failure("does_not_exist", 1, "cannot open");
}

#[test]
fn directory_is_refused() {
    let output = run(&[data("")]);
    assert_eq!(output.status.code(), Some(1));
    assert_eq!(stdout(&output), "");
}

#[test]
fn anything_but_one_argument_is_a_usage_error() {
    for args in [vec![], vec![data("basic.csv"), data("basic.csv")]] {
        let output = run(&args);
        assert_eq!(output.status.code(), Some(2));
        assert_eq!(stdout(&output), "");
        assert!(stderr(&output).contains("usage: payments-engine <transactions.csv>"));
    }
}
