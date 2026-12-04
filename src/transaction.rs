//! What each input row asks the engine to do.

use std::fmt;

use crate::money::Amount;

/// Identifies a client and their single asset account.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClientId(pub u16);

/// Identifies a transaction. Unique across all clients.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct TransactionId(pub u32);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Transaction {
    pub client: ClientId,
    pub transaction_id: TransactionId,
    pub kind: TransactionKind,
}

/// Only deposits and withdrawals carry an amount. The other kinds refer to an earlier deposit
/// by its transaction ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TransactionKind {
    Deposit(Amount),    // client wants to add funds to their account
    Withdrawal(Amount), // client wants to remove funds from their account
    Dispute,            // client wants to reverse a transaction by ID, holds the funds
    Resolve,            // held funds become available
    Chargeback,         // held funds are withdrawn and the account is immediately frozen
}

impl fmt::Display for ClientId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}

impl fmt::Display for TransactionId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(formatter)
    }
}
