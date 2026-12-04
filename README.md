# payments-engine

Reads transactions from a CSV file, applies deposits, withdrawals, disputes, resolves and
chargebacks to client accounts, and prints each account's final state as CSV.

## Usage

```sh
cargo run --release -- transactions.csv > accounts.csv
```

- Balances go to stdout as `client,available,held,total,locked`, with four decimal places.
- Skipped rows and refused transactions are reported on stderr as warnings, by row number with
  the header as row 1. Blank lines are not rows, so a row number is not always a line number.
- Exit codes: `0` success (warnings included), `1` the run failed, `2` wrong arguments.

> [!NOTE]
> Two behaviours may differ from other implementations (see [Decisions](docs/decisions.md)):
>
> - **A locked account refuses only withdrawals.** Deposits, disputes, resolves and
>   chargebacks still apply to it.
> - **Any valid row creates its client, even if its transaction is refused.** A client named
>   only in refused rows is listed with zero balances. Malformed rows create no client.

## Design

Only `main.rs` touches files, stdout and stderr, and only `csv_io` knows the CSV format.

| Layer | Module | Role |
| --- | --- | --- |
| Command line | `main.rs` | Wiring, warnings and exit codes. |
| CSV | `csv_io::input` | Streams CSV rows into `Transaction`s, one row at a time. |
| | `csv_io::output` | Writes the balances as CSV. |
| Payments | `engine` | Applies transactions; keeps the ledger that disputes refer to; dispute state machine. |
| | `account` | Balance changes. Each is all-or-nothing. |
| | `transaction` | `Transaction`, `TransactionKind`, and the `ClientId`/`TransactionId` newtypes. |
| | `money` | `Amount` (positive) and `Balance` (signed), both exact to four decimal places. |

The library never prints; it returns typed errors and the caller decides where they go:

- `InputError::InvalidRow`: a malformed row. Skipped with a warning.
- `Rejection`: a valid transaction that breaks a business rule. Ignored with a warning.
- Any other `InputError`, or an `OutputError`: fatal. Exit code 1.

Balances are written only after the whole input has been read, so a fatal error never leaves
half a CSV on stdout.

## Development

```sh
cargo test                                              # unit and CLI tests
cargo test --release --test large_input -- --ignored    # opt-in, ~1 GB, ~20 s
scripts/benchmark.sh [rows] [seed]                      # time and peak memory (GNU time)
cargo run --release --example generate -- 1000 > sample.csv
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo audit
```

Dependencies: `csv`, `serde`, `rust_decimal` and `thiserror`.

## Further reading

- [Decisions](docs/decisions.md): how ambiguous requirements were resolved, and why.
- [Correctness](docs/correctness.md): how each guarantee is enforced and tested.
- [Safety](docs/safety.md): unsafe code, hash flooding, file handling and dependencies.
- [Performance and scaling](docs/performance.md): memory, benchmarks, the ID range and
  concurrent streams.
