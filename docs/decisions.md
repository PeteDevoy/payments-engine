# Decisions

Where the requirements leave room, these choices were made as a bank would. Each justification
names what could go wrong otherwise.

## Disputes

| Ambiguous requirement | Decision | Justification |
| --- | --- | --- |
| Which transactions can be disputed? | Deposits only. | Otherwise a charged-back withdrawal would take the money from the client a second time instead of returning it. |
| A dispute of funds already withdrawn | Allowed: `available` can go below zero, and a chargeback can leave `total` negative. Withdrawals still need enough available funds. | Otherwise a client could avoid any dispute by withdrawing the funds first. The negative balance is the amount they owe, as when a bank reverses a bounced cheque that was already spent. |
| Disputing a deposit again | Allowed after a resolve, which returns the deposit to undisputed. A chargeback is final. | Refusing it would stop a client escalating a dispute decided against them; card networks let the card issuer escalate a contested chargeback through pre-arbitration and arbitration. A dispute and resolve leave the balances where they started, so repeating them cannot create or lose money. Disputing a charged-back deposit could reverse it twice. |
| A dispute of a deposit already under dispute | Ignored. | Holding the same funds twice would unbalance the books: twice the deposit held, with one dispute to settle it. |
| A dispute, resolve or chargeback naming a client other than the deposit's owner | Ignored. | Shared accounts are not supported, so client operations are isolated for security. Otherwise one client could freeze or reverse another's deposit; rules such as US Regulation E tie each dispute to the disputing customer's own account. |
| What a locked account still allows | Refuses withdrawals; still accepts deposits, disputes, resolves and chargebacks. | Allowing withdrawals would let money leave an account frozen after a chargeback. Refusing everything would bounce incoming payments and block further disputes. Many bank account freezes draw the same line. |

## Transactions

| Ambiguous requirement | Decision | Justification |
| --- | --- | --- |
| A reused transaction ID | A deposit or withdrawal reusing the ID of an earlier accepted deposit or withdrawal is refused. | Otherwise a replayed row would move money twice: a duplicate withdrawal debits the client again, and a duplicate deposit credits money that never arrived. Banks reject duplicate payment references for the same reason. Costs a set of withdrawal IDs (6–11 bytes each). |
| What a refused transaction changes | Nothing, except that a new client's record is created: any valid row naming a client creates them. Malformed rows never create a client. | A partly applied transaction would corrupt balances. Leaving out a client whose transactions were all refused would hide them from the report; creating clients from malformed rows could report accounts that do not exist. |
| What makes an amount valid | Greater than zero, at most four decimal places, nothing but digits and a point (no `+1`, `1e3` or `1_000`). Nothing is rounded. Trailing zeros do not count (`1.50000` is `1.5`). | Rounding or guessing at a format would silently credit or debit amounts nobody sent. There is precedent for this in UK banking: for example, a cheque whose amount in words and figures differ is returned unpaid rather than guessed at. Refusing `1.50000` would reject a correct payment, which a payment partner would likely object to. |
| An amount on a dispute, resolve or chargeback row | Ignored. | Trusting it would let a dispute hold or charge back a different amount from the one deposited. |
| A result beyond the range that keeps four exact decimal places (±7.9 × 10²⁴) | The transaction is refused. | Wrapping or rounding would silently corrupt a balance; crashing would lose every other client's results. |
| Capitalised types such as `Deposit` | Refused: lowercase only. | Guessing at other spellings risks applying a transaction the partner did not mean, as a bank returns a payment instruction with an unknown code. The warning makes the refused row visible. |

## Input and output

| Ambiguous requirement | Decision | Justification |
| --- | --- | --- |
| A malformed row | Skipped with a warning naming its row number and the reason; the run goes on and exits 0. | Stopping would withhold every client's balances because of one bad row, and skipping silently would hide a lost transaction. Banks likewise reject a single bad payment in a batch file, not the whole batch. |
| Which failures stop the run | Exit 1 if the file cannot be opened, reading fails part-way, the header lacks a required column or repeats one, or the input is UTF-16. | Carrying on would report balances from partial or misread input as if they were complete. A bank rejects a truncated batch file rather than post part of it. |
| Character encoding | UTF-8 with or without a byte order mark, which also covers ASCII and ASCII-only Latin-1. UTF-16 is refused with a clear message. A row that is not valid UTF-8 is skipped. | Guessing at other encodings could misread amounts or IDs. Without the explicit check, a UTF-16 file would fail with a misleading missing-header error, slowing down the fix. |
| How strict the CSV layout is | Accepted: whitespace around fields, quoted fields, columns in any order, `\n`, `\r\n` or `\r` line endings, blank lines, and dispute rows with or without the trailing amount field. Refused: a row with more fields than the header. | Refusing harmless layout differences would reject valid payments from exporters that differ in them. Accepting an extra field could misread an amount split by an unquoted comma: `1,000.00` would be read as `1`. |
| An empty file, or one with only the header | A valid empty batch: the output is the header alone. | Failing would raise a false alarm, and could stop an automated pipeline, on a day without transactions; a bank issues a statement with no activity rather than an error. |
| Output order and format | One row per client, in no particular order. Amounts always show four decimal places. | Sorting would cost time for an order nobody relies on. Fewer decimal places would round balances and misreport what clients hold. |
| How errors reach the caller | The library returns typed errors and never prints; the command line turns them into warnings and exit codes. | A library that printed its own errors could not be embedded in a service handling many TCP streams: failures could not be routed to logs, metrics or the sender, and would go unnoticed. |
| State between runs, crash recovery, streams sharing accounts | Out of scope: considered but not built (see [Concurrent streams](performance.md#concurrent-streams)). | Building them for an unknown need adds complexity, and with it more places for bugs that corrupt balances. |
| Crate name and toolchain | Crate `payments-engine`, edition 2021, minimum Rust 1.78 (`rust-version`), no `rust-toolchain.toml`. CI runs clippy and the tests on both stable and 1.78, plus `cargo fmt --check` and `cargo audit`. | A pinned version makes rustup download it before building, so the build would fail in an offline sandbox with a different toolchain. |
