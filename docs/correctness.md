# Correctness

| Property | Enforced by | Tested by |
| --- | --- | --- |
| `total = available + held` always | `total` is computed, never stored | `account` tests |
| Only allowed dispute steps happen | One exhaustive `match` in `engine::advance_dispute`; adding a state or event will not compile until every pair is handled | `dispute_state_machine_allows_only_valid_steps`: all 9 (state, event) pairs |
| No rounding, wrapping or overflow of money | `money` checks every result kept four decimal places; only checked arithmetic | `money`, `account` and engine tests at the largest and smallest balance |
| Deposits and withdrawals have an amount; dispute steps do not | `TransactionKind` variants | Compiler |
| Client and transaction IDs cannot be swapped | `ClientId(u16)` and `TransactionId(u32)` newtypes | Compiler |
| A refused transaction changes nothing | Account methods compute every new value before assigning any | Tests compare state before and after |
| Every [decision](decisions.md), end to end | | `tests/cli.rs` runs the binary on `tests/data/*.csv` and compares with `*.expected.csv` |
| Streaming at scale | | Opt-in 1 GB test: the first deposit is charged back after 1 GB of other rows |
| No panicking shortcuts | `unsafe_code` forbidden; clippy denies `unwrap`, `expect`, `panic`, indexing and integer overflow outside tests (the test-data generator may overflow) | `cargo clippy` in CI |

## Sample data

`tests/data` holds the inputs and their expected outputs, covering every business rule plus
ingestion: encodings, byte order marks, line endings, whitespace, quoting, trailing zeros, empty
files, blank lines, missing headers and malformed rows. If the `csv` and `serde` crates were
trusted entirely, these ingestion tests might be overkill. They are here because a parser can be
upgraded or swapped, and in transaction processing a silent parsing change costs money.
`.gitattributes` stops git from rewriting their bytes.

## Large input

The opt-in test in `tests/large_input.rs` pipes about 1 GB of generated rows through the binary.
The generator (`examples/generate.rs`) is seeded and self-contained, so the same arguments always
give the same rows. It replaces committing a large sample: 1 GB of realistic CSV still
compresses to about 270 MB with `xz`, above GitHub's 100 MB file limit.
