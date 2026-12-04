//! Opt-in load test: about 1 GB of generated transactions streamed through the binary.
//!
//! ```text
//! cargo test --release --test large_input -- --ignored
//! ```

// Tests may take panicking shortcuts: a panic here is a failed test.
#![allow(clippy::expect_used, clippy::indexing_slicing, clippy::unwrap_used)]

#[path = "../examples/generate.rs"]
#[allow(dead_code)]
mod generate;

use std::process::{Command, Stdio};
use std::thread;

use rust_decimal::Decimal;

/// About 1 GB of CSV.
const ROWS: u64 = 30_000_000;
const SEED: u64 = 1;

#[cfg(unix)]
#[test]
#[ignore = "streams about 1 GB; run with `cargo test --release --test large_input -- --ignored`"]
fn streams_a_gigabyte_and_still_settles_the_first_deposit() {
    // The input arrives through a pipe opened as /dev/stdin: nothing is written to disk.
    let mut engine = Command::new(env!("CARGO_BIN_EXE_payments-engine"))
        .arg("/dev/stdin")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .expect("binary should start");
    let input = engine.stdin.take().unwrap();
    let generator = thread::spawn(move || generate::write_transactions(ROWS, SEED, input));
    let output = engine.wait_with_output().unwrap();
    generator.join().unwrap().unwrap();

    assert!(output.status.success());
    let accounts = String::from_utf8(output.stdout).unwrap();
    let rows: Vec<&str> = accounts.lines().skip(1).collect();
    assert_eq!(rows.len(), 65_536, "every client should appear once");
    assert!(rows.contains(&"0,0.0000,0.0000,0.0000,true"), "canary");
    for row in rows {
        let fields: Vec<&str> = row.split(',').collect();
        let [available, held, total] =
            [1, 2, 3].map(|index| Decimal::from_str_exact(fields[index]).unwrap());
        assert_eq!(available + held, total, "{row}");
    }
}
