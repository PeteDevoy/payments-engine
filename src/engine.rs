//! Applies transactions to client accounts, including the dispute lifecycle of deposits.

use std::collections::{HashMap, HashSet};

use thiserror::Error;

use crate::account::{Account, AccountError};
use crate::money::Amount;
use crate::transaction::{ClientId, Transaction, TransactionId, TransactionKind};

/// Client accounts plus the transaction history that later disputes refer to.
#[derive(Debug, Default)]
pub struct Engine {
    accounts: HashMap<ClientId, Account>,
    ledger: Ledger,
}

/// Why the engine refused a transaction. A refused transaction changes nothing, except that
/// the client's account is created if it did not exist yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum Rejection {
    #[error("transaction {0} was already processed")]
    DuplicateTransaction(TransactionId),
    #[error("no deposit has transaction ID {0}")]
    UnknownDeposit(TransactionId),
    #[error("transaction {transaction_id} belongs to client {owner}")]
    WrongClient {
        transaction_id: TransactionId,
        owner: ClientId,
    },
    #[error("{event:?} refused: the deposit is {state:?}")]
    InvalidDisputeStep {
        state: DisputeState,
        event: DisputeEvent,
    },
    #[error(transparent)]
    Account(#[from] AccountError),
}

/// Where a deposit is in its dispute lifecycle. A resolve returns it to `Undisputed`, so it
/// can be disputed again. `ChargedBack` is final.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisputeState {
    Undisputed,
    Disputed,
    ChargedBack,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DisputeEvent {
    Dispute,
    Resolve,
    Chargeback,
}

/// Accepted transactions that later rows may refer to.
#[derive(Debug, Default)]
struct Ledger {
    deposits: HashMap<TransactionId, Deposit>,
    /// Only the IDs: withdrawals cannot be disputed, but their IDs must not be reused.
    withdrawal_ids: HashSet<TransactionId>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Deposit {
    client: ClientId,
    amount: Amount,
    state: DisputeState,
}

impl Engine {
    pub fn apply(&mut self, transaction: Transaction) -> Result<(), Rejection> {
        let Transaction {
            client,
            transaction_id,
            kind,
        } = transaction;
        // Any valid transaction creates the client's account, even one refused below.
        let account = self.accounts.entry(client).or_default();
        let ledger = &mut self.ledger;
        match kind {
            TransactionKind::Deposit(amount) => {
                ledger.ensure_unused(transaction_id)?;
                account.deposit(amount)?;
                ledger.record_deposit(transaction_id, client, amount);
            }
            TransactionKind::Withdrawal(amount) => {
                ledger.ensure_unused(transaction_id)?;
                account.withdraw(amount)?;
                ledger.record_withdrawal(transaction_id);
            }
            TransactionKind::Dispute => {
                let deposit = ledger.find_deposit(client, transaction_id)?;
                advance_dispute(account, deposit, DisputeEvent::Dispute)?;
            }
            TransactionKind::Resolve => {
                let deposit = ledger.find_deposit(client, transaction_id)?;
                advance_dispute(account, deposit, DisputeEvent::Resolve)?;
            }
            TransactionKind::Chargeback => {
                let deposit = ledger.find_deposit(client, transaction_id)?;
                advance_dispute(account, deposit, DisputeEvent::Chargeback)?;
            }
        }
        Ok(())
    }

    /// Every account seen so far, in no particular order.
    pub fn accounts(&self) -> impl Iterator<Item = (ClientId, &Account)> {
        self.accounts
            .iter()
            .map(|(client, account)| (*client, account))
    }
}

/// The dispute state machine: the only place a deposit's dispute state changes, together with
/// the balance change each step makes.
fn advance_dispute(
    account: &mut Account,
    deposit: &mut Deposit,
    event: DisputeEvent,
) -> Result<(), Rejection> {
    use DisputeEvent::{Chargeback, Dispute, Resolve};
    use DisputeState::{ChargedBack, Disputed, Undisputed};

    deposit.state = match (deposit.state, event) {
        (Undisputed, Dispute) => {
            account.hold(deposit.amount)?;
            Disputed
        }
        (Disputed, Resolve) => {
            account.release(deposit.amount)?;
            Undisputed
        }
        (Disputed, Chargeback) => {
            account.charge_back(deposit.amount)?;
            ChargedBack
        }
        // avoided simple _ here so this will not compile if a new state or event is added
        (Undisputed, Resolve | Chargeback) | (Disputed, Dispute) | (ChargedBack, _) => {
            return Err(Rejection::InvalidDisputeStep {
                state: deposit.state,
                event,
            })
        }
    };
    Ok(())
}

impl Ledger {
    fn ensure_unused(&self, transaction_id: TransactionId) -> Result<(), Rejection> {
        let is_used = self.deposits.contains_key(&transaction_id)
            || self.withdrawal_ids.contains(&transaction_id);
        if is_used {
            return Err(Rejection::DuplicateTransaction(transaction_id));
        }
        Ok(())
    }

    fn record_deposit(&mut self, transaction_id: TransactionId, client: ClientId, amount: Amount) {
        let deposit = Deposit {
            client,
            amount,
            state: DisputeState::Undisputed,
        };
        self.deposits.insert(transaction_id, deposit);
    }

    fn record_withdrawal(&mut self, transaction_id: TransactionId) {
        self.withdrawal_ids.insert(transaction_id);
    }

    /// The deposit `transaction_id` refers to, provided it belongs to `client`.
    fn find_deposit(
        &mut self,
        client: ClientId,
        transaction_id: TransactionId,
    ) -> Result<&mut Deposit, Rejection> {
        let deposit = self
            .deposits
            .get_mut(&transaction_id)
            .ok_or(Rejection::UnknownDeposit(transaction_id))?;
        if deposit.client != client {
            return Err(Rejection::WrongClient {
                transaction_id,
                owner: deposit.client,
            });
        }
        Ok(deposit)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn transaction(client: u16, transaction_id: u32, kind: TransactionKind) -> Transaction {
        Transaction {
            client: ClientId(client),
            transaction_id: TransactionId(transaction_id),
            kind,
        }
    }

    fn deposit(client: u16, transaction_id: u32, amount: &str) -> Transaction {
        transaction(
            client,
            transaction_id,
            TransactionKind::Deposit(amount.parse().unwrap()),
        )
    }

    fn withdrawal(client: u16, transaction_id: u32, amount: &str) -> Transaction {
        let amount = amount.parse().unwrap();
        transaction(client, transaction_id, TransactionKind::Withdrawal(amount))
    }

    fn dispute(client: u16, transaction_id: u32) -> Transaction {
        transaction(client, transaction_id, TransactionKind::Dispute)
    }

    fn resolve(client: u16, transaction_id: u32) -> Transaction {
        transaction(client, transaction_id, TransactionKind::Resolve)
    }

    fn chargeback(client: u16, transaction_id: u32) -> Transaction {
        transaction(client, transaction_id, TransactionKind::Chargeback)
    }

    const ACCEPTED: &str = "transaction should be accepted";

    /// Available, held, total and locked of `client`, as printed.
    fn summary(engine: &Engine, client: u16) -> (String, String, String, bool) {
        let account = &engine.accounts[&ClientId(client)];
        (
            account.available().to_string(),
            account.held().to_string(),
            account.total().unwrap().to_string(),
            account.is_locked(),
        )
    }

    fn expected(
        available: &str,
        held: &str,
        total: &str,
        is_locked: bool,
    ) -> (String, String, String, bool) {
        (available.into(), held.into(), total.into(), is_locked)
    }

    #[test]
    fn deposits_and_withdrawals_update_each_client_separately() {
        let mut engine = Engine::default();
        let jane = 1; //client_id
        let bob = 2; //client_id
        let tx_a = 1;
        let tx_b = 2;
        let tx_c = 3;
        let tx_d = 4;
        let tx_e = 5;

        for transaction in [
            deposit(jane, tx_a, "1.0"),
            deposit(bob, tx_b, "2.0"),
            deposit(jane, tx_c, "2.0"),
            withdrawal(jane, tx_d, "1.5"),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }
        assert_eq!(
            engine.apply(withdrawal(bob, tx_e, "3.0")),
            Err(Rejection::Account(AccountError::InsufficientFunds))
        );

        assert_eq!(
            summary(&engine, jane),
            // available, held, total, is_locked
            expected("1.5000", "0.0000", "1.5000", false)
        );
        assert_eq!(
            summary(&engine, bob),
            // available, held, total, is_locked
            expected("2.0000", "0.0000", "2.0000", false)
        );
    }

    #[test]
    fn failed_withdrawal_is_reported_and_changes_nothing() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;
        let tx_b = 2;

        engine.apply(deposit(client_id, tx_a, "2")).expect(ACCEPTED);
        assert_eq!(
            engine.apply(withdrawal(client_id, tx_b, "3")),
            Err(Rejection::Account(AccountError::InsufficientFunds))
        );

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("2.0000", "0.0000", "2.0000", false)
        );
    }

    #[test]
    fn dispute_holds_the_deposited_amount() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;
        let tx_b = 2;

        for transaction in [
            deposit(client_id, tx_a, "10"),
            deposit(client_id, tx_b, "5"),
            dispute(client_id, tx_a),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("5.0000", "10.0000", "15.0000", false)
        );
    }

    #[test]
    fn resolve_releases_the_held_amount() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;

        for transaction in [
            deposit(client_id, tx_a, "10"),
            dispute(client_id, tx_a),
            resolve(client_id, tx_a),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("10.0000", "0.0000", "10.0000", false)
        );
    }

    #[test]
    fn chargeback_removes_the_held_amount_and_locks_the_account() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;
        let tx_b = 2;

        for transaction in [
            deposit(client_id, tx_a, "10"),
            deposit(client_id, tx_b, "5"),
            dispute(client_id, tx_a),
            chargeback(client_id, tx_a),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("5.0000", "0.0000", "5.0000", true)
        );
    }

    #[test]
    fn dispute_of_spent_funds_makes_available_negative() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;
        let tx_b = 2;

        for transaction in [
            deposit(client_id, tx_a, "10"),
            withdrawal(client_id, tx_b, "8"),
            dispute(client_id, tx_a),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("-8.0000", "10.0000", "2.0000", false)
        );
    }

    #[test]
    fn chargeback_of_spent_funds_leaves_a_negative_total() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;
        let tx_b = 2;

        for transaction in [
            deposit(client_id, tx_a, "10"),
            withdrawal(client_id, tx_b, "8"),
            dispute(client_id, tx_a),
            chargeback(client_id, tx_a),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("-8.0000", "0.0000", "-8.0000", true)
        );
    }

    /// Every (state, event) pair: the three allowed steps and the six refused ones.
    #[test]
    fn dispute_state_machine_allows_only_valid_steps() {
        use DisputeEvent::{Chargeback, Dispute, Resolve};
        use DisputeState::{ChargedBack, Disputed, Undisputed};

        let cases = [
            (Undisputed, Dispute, Some(Disputed)),
            (Undisputed, Resolve, None),
            (Undisputed, Chargeback, None),
            (Disputed, Dispute, None),
            (Disputed, Resolve, Some(Undisputed)),
            (Disputed, Chargeback, Some(ChargedBack)),
            (ChargedBack, Dispute, None),
            (ChargedBack, Resolve, None),
            (ChargedBack, Chargeback, None),
        ];
        for (state, event, next_state) in cases {
            let mut account = Account::default();
            account.deposit("100".parse().unwrap()).unwrap();
            if state == Disputed {
                account.hold("1".parse().unwrap()).unwrap();
            }
            let mut deposit = Deposit {
                client: ClientId(1),
                amount: "1".parse().unwrap(),
                state,
            };
            let untouched = account.clone();
            let result = advance_dispute(&mut account, &mut deposit, event);
            match next_state {
                Some(next_state) => {
                    assert_eq!(result, Ok(()), "{state:?} + {event:?}");
                    assert_eq!(deposit.state, next_state, "{state:?} + {event:?}");
                }
                None => {
                    let refusal = Err(Rejection::InvalidDisputeStep { state, event });
                    assert_eq!(result, refusal, "{state:?} + {event:?}");
                    assert_eq!(deposit.state, state, "{state:?} + {event:?}");
                    assert_eq!(account, untouched, "{state:?} + {event:?}");
                }
            }
        }
    }

    #[test]
    fn repeated_dispute_does_not_hold_funds_twice() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;

        for transaction in [deposit(client_id, tx_a, "10"), dispute(client_id, tx_a)] {
            engine.apply(transaction).expect(ACCEPTED);
        }
        assert_eq!(
            engine.apply(dispute(client_id, tx_a)),
            Err(Rejection::InvalidDisputeStep {
                state: DisputeState::Disputed,
                event: DisputeEvent::Dispute,
            })
        );

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("0.0000", "10.0000", "10.0000", false)
        );
    }

    #[test]
    fn resolved_deposit_can_be_disputed_again_and_charged_back() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;

        for transaction in [
            deposit(client_id, tx_a, "10"),
            dispute(client_id, tx_a),
            resolve(client_id, tx_a),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }
        // The deposit is undisputed again: resolving or charging it back needs a new dispute.
        for (step, event) in [
            (resolve(client_id, tx_a), DisputeEvent::Resolve),
            (chargeback(client_id, tx_a), DisputeEvent::Chargeback),
        ] {
            assert_eq!(
                engine.apply(step),
                Err(Rejection::InvalidDisputeStep {
                    state: DisputeState::Undisputed,
                    event,
                })
            );
        }
        for transaction in [dispute(client_id, tx_a), chargeback(client_id, tx_a)] {
            engine.apply(transaction).expect(ACCEPTED);
        }

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("0.0000", "0.0000", "0.0000", true)
        );
    }

    #[test]
    fn charged_back_deposit_cannot_be_charged_back_again() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;
        let tx_b = 2;

        for transaction in [
            deposit(client_id, tx_a, "10"),
            deposit(client_id, tx_b, "10"),
            dispute(client_id, tx_a),
            chargeback(client_id, tx_a),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }
        assert_eq!(
            engine.apply(chargeback(client_id, tx_a)),
            Err(Rejection::InvalidDisputeStep {
                state: DisputeState::ChargedBack,
                event: DisputeEvent::Chargeback,
            })
        );
        assert_eq!(
            engine.apply(dispute(client_id, tx_a)),
            Err(Rejection::InvalidDisputeStep {
                state: DisputeState::ChargedBack,
                event: DisputeEvent::Dispute,
            })
        );

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("10.0000", "0.0000", "10.0000", true)
        );
    }

    #[test]
    fn dispute_steps_for_unknown_transactions_are_refused() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;
        let unknown_tx = 99;

        engine
            .apply(deposit(client_id, tx_a, "10"))
            .expect(ACCEPTED);
        for step in [
            dispute(client_id, unknown_tx),
            resolve(client_id, unknown_tx),
            chargeback(client_id, unknown_tx),
        ] {
            assert_eq!(
                engine.apply(step),
                Err(Rejection::UnknownDeposit(TransactionId(unknown_tx)))
            );
        }

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("10.0000", "0.0000", "10.0000", false)
        );
    }

    #[test]
    fn withdrawals_cannot_be_disputed() {
        let mut engine = Engine::default();
        let client_id = 1;
        let deposit_tx = 1;
        let withdrawal_tx = 2;

        for transaction in [
            deposit(client_id, deposit_tx, "10"),
            withdrawal(client_id, withdrawal_tx, "4"),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }
        assert_eq!(
            engine.apply(dispute(client_id, withdrawal_tx)),
            Err(Rejection::UnknownDeposit(TransactionId(withdrawal_tx)))
        );

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("6.0000", "0.0000", "6.0000", false)
        );
    }

    #[test]
    fn dispute_steps_naming_another_client_are_refused() {
        let mut engine = Engine::default();
        let jane = 1;
        let bob = 2;
        let tx_a = 1;
        let refusal = Err(Rejection::WrongClient {
            transaction_id: TransactionId(tx_a),
            owner: ClientId(jane),
        });

        engine.apply(deposit(jane, tx_a, "10")).expect(ACCEPTED);
        assert_eq!(engine.apply(dispute(bob, tx_a)), refusal);
        engine.apply(dispute(jane, tx_a)).expect(ACCEPTED);
        assert_eq!(engine.apply(resolve(bob, tx_a)), refusal);
        assert_eq!(engine.apply(chargeback(bob, tx_a)), refusal);

        assert_eq!(
            summary(&engine, jane),
            // available, held, total, is_locked
            expected("0.0000", "10.0000", "10.0000", false)
        );
        assert_eq!(
            summary(&engine, bob),
            // available, held, total, is_locked
            expected("0.0000", "0.0000", "0.0000", false)
        );
    }

    #[test]
    fn reused_transaction_ids_are_refused() {
        let mut engine = Engine::default();
        let jane = 1;
        let bob = 2;
        let deposit_tx = 1;
        let withdrawal_tx = 2;

        for transaction in [
            deposit(jane, deposit_tx, "10"),
            withdrawal(jane, withdrawal_tx, "1"),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }
        for replay in [
            deposit(jane, deposit_tx, "10"),
            withdrawal(jane, deposit_tx, "1"),
            withdrawal(jane, withdrawal_tx, "1"),
            deposit(bob, withdrawal_tx, "5"),
        ] {
            let duplicate_id = replay.transaction_id;
            assert_eq!(
                engine.apply(replay),
                Err(Rejection::DuplicateTransaction(duplicate_id))
            );
        }

        assert_eq!(
            summary(&engine, jane),
            // available, held, total, is_locked
            expected("9.0000", "0.0000", "9.0000", false)
        );
    }

    #[test]
    fn id_of_a_refused_withdrawal_can_be_used_later() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;

        assert_eq!(
            engine.apply(withdrawal(client_id, tx_a, "5")),
            Err(Rejection::Account(AccountError::InsufficientFunds))
        );
        engine.apply(deposit(client_id, tx_a, "5")).expect(ACCEPTED);

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("5.0000", "0.0000", "5.0000", false)
        );
    }

    #[test]
    fn refused_transactions_still_create_the_client_account() {
        let mut engine = Engine::default();
        let jane = 7;
        let bob = 8;
        let tx_a = 1;
        let unknown_tx = 99;

        assert_eq!(
            engine.apply(withdrawal(jane, tx_a, "5")),
            Err(Rejection::Account(AccountError::InsufficientFunds))
        );
        assert_eq!(
            engine.apply(dispute(bob, unknown_tx)),
            Err(Rejection::UnknownDeposit(TransactionId(unknown_tx)))
        );

        assert_eq!(
            summary(&engine, jane),
            // available, held, total, is_locked
            expected("0.0000", "0.0000", "0.0000", false)
        );
        assert_eq!(
            summary(&engine, bob),
            // available, held, total, is_locked
            expected("0.0000", "0.0000", "0.0000", false)
        );
    }

    #[test]
    fn locked_account_accepts_deposits_and_dispute_steps_but_not_withdrawals() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;
        let tx_b = 2;
        let tx_c = 3;
        let tx_d = 4;

        for transaction in [
            deposit(client_id, tx_a, "10"),
            deposit(client_id, tx_b, "5"),
            dispute(client_id, tx_a),
            chargeback(client_id, tx_a),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }

        // The account is now locked.
        engine.apply(deposit(client_id, tx_c, "2")).expect(ACCEPTED);
        assert_eq!(
            engine.apply(withdrawal(client_id, tx_d, "1")),
            Err(Rejection::Account(AccountError::Locked))
        );
        for transaction in [dispute(client_id, tx_b), chargeback(client_id, tx_b)] {
            engine.apply(transaction).expect(ACCEPTED);
        }

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected("2.0000", "0.0000", "2.0000", true)
        );
    }

    #[test]
    fn handles_the_extreme_client_and_transaction_ids() {
        let mut engine = Engine::default();
        let lowest_client = u16::MIN;
        let highest_client = u16::MAX;
        let lowest_tx = u32::MIN;
        let highest_tx = u32::MAX;

        for transaction in [
            deposit(lowest_client, lowest_tx, "1"),
            deposit(highest_client, highest_tx, "2"),
            dispute(highest_client, highest_tx),
        ] {
            engine.apply(transaction).expect(ACCEPTED);
        }

        assert_eq!(
            summary(&engine, lowest_client),
            // available, held, total, is_locked
            expected("1.0000", "0.0000", "1.0000", false)
        );
        assert_eq!(
            summary(&engine, highest_client),
            // available, held, total, is_locked
            expected("0.0000", "2.0000", "2.0000", false)
        );
    }

    #[test]
    fn deposit_that_overflows_the_balance_is_refused_and_not_recorded() {
        let mut engine = Engine::default();
        let client_id = 1;
        let tx_a = 1;
        let tx_b = 2;
        let largest_balance = "7922816251426433759354395.0335";

        engine
            .apply(deposit(client_id, tx_a, largest_balance))
            .expect(ACCEPTED);
        assert_eq!(
            engine.apply(deposit(client_id, tx_b, "0.0001")),
            Err(Rejection::Account(AccountError::OutOfRange))
        );
        assert_eq!(
            engine.apply(dispute(client_id, tx_b)),
            Err(Rejection::UnknownDeposit(TransactionId(tx_b)))
        );

        assert_eq!(
            summary(&engine, client_id),
            // available, held, total, is_locked
            expected(largest_balance, "0.0000", largest_balance, false)
        );
    }
}
