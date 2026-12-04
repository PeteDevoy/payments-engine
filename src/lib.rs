//! A streaming payments engine.
//!
//! [`csv_io::input::TransactionReader`] parses CSV rows into [`transaction::Transaction`]s,
//! [`engine::Engine`] applies them to client accounts and [`csv_io::output::write_accounts`]
//! reports the balances. Only `csv_io` knows the CSV format. Nothing here prints: problems come
//! back as values, and the caller decides where they go.

// Tests may take panicking shortcuts: a panic there is a failed test. Set here rather than in
// clippy.toml, whose per-lint test settings Clippy 1.78 does not recognise.
#![cfg_attr(
    test,
    allow(
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        clippy::unwrap_used
    )
)]

pub mod account;
pub mod csv_io;
pub mod engine;
pub mod money;
pub mod transaction;
