//! Writes synthetic transactions as CSV, for benchmarks and load tests.
//!
//! ```text
//! cargo run --release --example generate -- <rows> [seed] > transactions.csv
//! ```
//!
//! The same rows and seed always give the same output. Client 0 is a canary: its deposit is the
//! first row and is disputed and charged back in the last two, so however much input lies in
//! between, the result must include `0,0.0000,0.0000,0.0000,true`.

// Synthetic data only: wrapping or saturating here cannot affect any balance.
#![allow(clippy::arithmetic_side_effects)]

use std::io::{self, BufWriter, Write};
use std::process::ExitCode;

/// The canary deposit, the canary dispute and the canary chargeback.
const MIN_ROWS: u64 = 3;
const DEFAULT_SEED: u64 = 1;
const CANARY_CLIENT: u16 = 0;

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let rows = args.next().and_then(|text| text.parse::<u64>().ok());
    let seed = args
        .next()
        .map_or(Ok(DEFAULT_SEED), |text| text.parse::<u64>());
    let (Some(rows @ MIN_ROWS..), Ok(seed)) = (rows, seed) else {
        let _ = writeln!(
            io::stderr(),
            "usage: generate <rows, at least {MIN_ROWS}> [seed]"
        );
        return ExitCode::from(2);
    };
    match write_transactions(rows, seed, io::stdout().lock()) {
        Ok(()) => ExitCode::SUCCESS,
        // The reader stopping early, as `| head` does, is not a failure.
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => ExitCode::SUCCESS,
        Err(error) => {
            let _ = writeln!(io::stderr(), "error: {error}");
            ExitCode::FAILURE
        }
    }
}

/// Writes a header and `rows` rows: about 60% deposits, 30% withdrawals and 10% dispute steps.
/// Transaction IDs are unique but unordered, and dispute steps refer to earlier transactions.
pub fn write_transactions(rows: u64, seed: u64, output: impl Write) -> io::Result<()> {
    let mut output = BufWriter::new(output);
    let mut generator = Generator {
        random: SplitMix64(seed),
        next_number: 1,
        last_disputed: 1,
    };
    let canary_id = transaction_id(0);
    writeln!(output, "type,client,tx,amount")?;
    writeln!(output, "deposit,{CANARY_CLIENT},{canary_id},100.0000")?;
    for _ in MIN_ROWS..rows {
        generator.write_row(&mut output)?;
    }
    writeln!(output, "dispute,{CANARY_CLIENT},{canary_id},")?;
    writeln!(output, "chargeback,{CANARY_CLIENT},{canary_id},")?;
    output.flush()
}

struct Generator {
    random: SplitMix64,
    /// Deposits and withdrawals are numbered from 1; the canary deposit is number 0.
    next_number: u32,
    last_disputed: u32,
}

impl Generator {
    fn write_row(&mut self, output: &mut impl Write) -> io::Result<()> {
        match self.random.below(100) {
            0..=59 => self.write_movement(output, "deposit", 10_000),
            60..=89 => self.write_movement(output, "withdrawal", 1_000),
            90..=95 => {
                self.last_disputed = self.earlier_number();
                write_dispute_step(output, "dispute", self.last_disputed)
            }
            96..=98 => write_dispute_step(output, "resolve", self.last_disputed),
            _ => write_dispute_step(output, "chargeback", self.last_disputed),
        }
    }

    fn write_movement(
        &mut self,
        output: &mut impl Write,
        kind: &str,
        max_whole: u64,
    ) -> io::Result<()> {
        let number = self.next_number;
        self.next_number = number.wrapping_add(1);
        let whole = self.random.below(max_whole);
        let fraction = 1 + self.random.below(9_999);
        let (client, id) = (client_of(number), transaction_id(number));
        writeln!(output, "{kind},{client},{id},{whole}.{fraction:04}")
    }

    /// A deposit or withdrawal written earlier, or the first one if none has been yet.
    fn earlier_number(&mut self) -> u32 {
        let written = u64::from(self.next_number.saturating_sub(1)).max(1);
        let offset = u32::try_from(self.random.below(written)).unwrap_or(0);
        1 + offset
    }
}

fn write_dispute_step(output: &mut impl Write, kind: &str, number: u32) -> io::Result<()> {
    let (client, id) = (client_of(number), transaction_id(number));
    writeln!(output, "{kind},{client},{id},")
}

/// Spreads numbers over every ID without repeats: multiplying by an odd constant is a
/// one-to-one mapping of the `u32` values.
fn transaction_id(number: u32) -> u32 {
    number.wrapping_mul(0x9E37_79B1)
}

/// Client 1 to 65535 for every number but the canary's.
fn client_of(number: u32) -> u16 {
    if number == 0 {
        return CANARY_CLIENT;
    }
    let spread = mix(u64::from(number)) % u64::from(u16::MAX);
    1 + u16::try_from(spread).unwrap_or(0)
}

/// SplitMix64: small, fast and defined entirely here, so the output never changes with a
/// library upgrade.
struct SplitMix64(u64);

impl SplitMix64 {
    /// A number in `0..bound`, for a non-zero `bound`.
    fn below(&mut self, bound: u64) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        mix(self.0) % bound
    }
}

fn mix(mut value: u64) -> u64 {
    value = (value ^ (value >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    value = (value ^ (value >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    value ^ (value >> 31)
}
