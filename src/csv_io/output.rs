//! Writes account balances as CSV.

use std::io::{self, Write};

use serde::Serialize;
use thiserror::Error;

use crate::account::Account;
use crate::money::Balance;
use crate::transaction::ClientId;

const HEADER: [&str; 5] = ["client", "available", "held", "total", "locked"];

#[derive(Debug, Error)]
pub enum OutputError {
    #[error("failed to write output: {0}")]
    Csv(#[from] csv::Error),
    #[error("failed to write output: {0}")]
    Io(#[from] io::Error),
    #[error("total balance of client {0} is out of range")]
    TotalOutOfRange(ClientId),
}

#[derive(Debug, Serialize)]
struct AccountRow {
    client: u16,
    available: Balance,
    held: Balance,
    total: Balance,
    locked: bool,
}

/// Writes the header, then one row per account in the order given.
pub fn write_accounts<'a>(
    output: impl Write,
    accounts: impl IntoIterator<Item = (ClientId, &'a Account)>,
) -> Result<(), OutputError> {
    // The header is written by hand so that an input without transactions still gets one.
    let mut writer = csv::WriterBuilder::new()
        .has_headers(false)
        .from_writer(output);
    writer.write_record(HEADER)?;
    for (client, account) in accounts {
        writer.serialize(to_row(client, account)?)?;
    }
    writer.flush()?;
    Ok(())
}

fn to_row(client: ClientId, account: &Account) -> Result<AccountRow, OutputError> {
    Ok(AccountRow {
        client: client.0,
        available: account.available(),
        held: account.held(),
        total: account
            .total()
            .ok_or(OutputError::TotalOutOfRange(client))?,
        locked: account.is_locked(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::Engine;
    use crate::transaction::{Transaction, TransactionId, TransactionKind};

    fn written(engine: &Engine) -> String {
        let mut output = Vec::new();
        write_accounts(&mut output, engine.accounts()).unwrap();
        String::from_utf8(output).unwrap()
    }

    #[test]
    fn writes_only_the_header_when_there_are_no_accounts() {
        assert_eq!(
            written(&Engine::default()),
            "client,available,held,total,locked\n"
        );
    }

    #[test]
    fn writes_balances_with_four_decimal_places() {
        let mut engine = Engine::default();
        let deposit = Transaction {
            client: ClientId(3),
            transaction_id: TransactionId(1),
            kind: TransactionKind::Deposit("1.5".parse().unwrap()),
        };
        engine.apply(deposit).expect("deposit should be accepted");
        assert_eq!(
            written(&engine),
            "client,available,held,total,locked\n3,1.5000,0.0000,1.5000,false\n"
        );
    }
}
