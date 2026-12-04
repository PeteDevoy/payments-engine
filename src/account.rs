//! A client's asset account and the balance changes it allows.

use thiserror::Error;

use crate::money::{Amount, Balance};

/// The total is derived as `available + held` rather than stored, so the three can never
/// disagree. Every change is all-or-nothing: a refused change leaves the account untouched.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Account {
    available: Balance,
    held: Balance,
    is_locked: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum AccountError {
    #[error("insufficient available funds")]
    InsufficientFunds,
    #[error("account is locked")]
    Locked,
    #[error("balance would leave the supported range")]
    OutOfRange,
}

impl Account {
    pub fn available(&self) -> Balance {
        self.available
    }

    pub fn held(&self) -> Balance {
        self.held
    }

    /// `None` only if `available + held` is out of range, which `Account::deposit` prevents.
    pub fn total(&self) -> Option<Balance> {
        self.available.checked_add(self.held)
    }

    pub fn is_locked(&self) -> bool {
        self.is_locked
    }

    /// Credits the account. A locked account still accepts deposits, like a frozen bank account.
    pub(crate) fn deposit(&mut self, amount: Amount) -> Result<(), AccountError> {
        let available = add(self.available, amount)?;
        // The total only grows here, so this is the one place it needs a range check.
        available
            .checked_add(self.held)
            .ok_or(AccountError::OutOfRange)?;
        self.available = available;
        Ok(())
    }

    pub(crate) fn withdraw(&mut self, amount: Amount) -> Result<(), AccountError> {
        if self.is_locked {
            return Err(AccountError::Locked);
        }
        if self.available < Balance::from(amount) {
            return Err(AccountError::InsufficientFunds);
        }
        self.available = subtract(self.available, amount)?;
        Ok(())
    }

    /// Moves disputed funds from available to held. Available can go negative: the dispute
    /// stands even if the client has already spent the funds.
    pub(crate) fn hold(&mut self, amount: Amount) -> Result<(), AccountError> {
        let available = subtract(self.available, amount)?;
        let held = add(self.held, amount)?;
        self.available = available;
        self.held = held;
        Ok(())
    }

    /// Moves funds of a resolved dispute from held back to available.
    pub(crate) fn release(&mut self, amount: Amount) -> Result<(), AccountError> {
        let held = subtract(self.held, amount)?;
        let available = add(self.available, amount)?;
        self.held = held;
        self.available = available;
        Ok(())
    }

    /// Removes charged-back funds from held, then locks the account.
    pub(crate) fn charge_back(&mut self, amount: Amount) -> Result<(), AccountError> {
        self.held = subtract(self.held, amount)?;
        self.is_locked = true;
        Ok(())
    }
}

fn add(balance: Balance, amount: Amount) -> Result<Balance, AccountError> {
    balance
        .checked_add(amount.into())
        .ok_or(AccountError::OutOfRange)
}

fn subtract(balance: Balance, amount: Amount) -> Result<Balance, AccountError> {
    balance
        .checked_sub(amount.into())
        .ok_or(AccountError::OutOfRange)
}

#[cfg(test)]
mod tests {
    use super::*;

    const MAX: &str = "7922816251426433759354395.0335";

    fn amount(text: &str) -> Amount {
        text.parse().unwrap()
    }

    /// Asserts available, held and total, in that order.
    fn assert_balances(account: &Account, expected: [&str; 3]) {
        let total = account.total().unwrap();
        let actual =
            [account.available(), account.held(), total].map(|balance| balance.to_string());
        assert_eq!(actual, expected);
    }

    fn account_with(deposit: &str) -> Account {
        let mut account = Account::default();
        account.deposit(amount(deposit)).unwrap();
        account
    }

    #[test]
    fn starts_empty_and_unlocked() {
        let account = Account::default();
        assert_balances(&account, ["0.0000", "0.0000", "0.0000"]);
        assert!(!account.is_locked());
    }

    #[test]
    fn deposit_increases_available_and_total() {
        let mut account = account_with("1.5");
        account.deposit(amount("0.0001")).unwrap();
        assert_balances(&account, ["1.5001", "0.0000", "1.5001"]);
    }

    #[test]
    fn withdrawal_decreases_available_and_total() {
        let mut account = account_with("3");
        account.withdraw(amount("1.25")).unwrap();
        assert_balances(&account, ["1.7500", "0.0000", "1.7500"]);
    }

    #[test]
    fn withdrawal_of_exactly_the_available_funds_succeeds() {
        let mut account = account_with("2");
        account.withdraw(amount("2")).unwrap();
        assert_balances(&account, ["0.0000", "0.0000", "0.0000"]);
    }

    #[test]
    fn withdrawal_beyond_available_funds_changes_nothing() {
        let mut account = account_with("2");
        assert_eq!(
            account.withdraw(amount("2.0001")),
            Err(AccountError::InsufficientFunds)
        );
        assert_balances(&account, ["2.0000", "0.0000", "2.0000"]);
    }

    #[test]
    fn withdrawal_cannot_use_held_funds() {
        let mut account = account_with("10");
        account.hold(amount("8")).unwrap();
        assert_eq!(
            account.withdraw(amount("3")),
            Err(AccountError::InsufficientFunds)
        );
        assert_balances(&account, ["2.0000", "8.0000", "10.0000"]);
    }

    #[test]
    fn hold_moves_funds_from_available_to_held() {
        let mut account = account_with("10");
        account.hold(amount("4")).unwrap();
        assert_balances(&account, ["6.0000", "4.0000", "10.0000"]);
    }

    #[test]
    fn hold_can_make_available_negative() {
        let mut account = account_with("10");
        account.withdraw(amount("8")).unwrap();
        account.hold(amount("10")).unwrap();
        assert_balances(&account, ["-8.0000", "10.0000", "2.0000"]);
    }

    #[test]
    fn release_moves_funds_from_held_to_available() {
        let mut account = account_with("10");
        account.hold(amount("4")).unwrap();
        account.release(amount("4")).unwrap();
        assert_balances(&account, ["10.0000", "0.0000", "10.0000"]);
    }

    #[test]
    fn charge_back_removes_held_funds_and_locks() {
        let mut account = account_with("10");
        account.hold(amount("4")).unwrap();
        account.charge_back(amount("4")).unwrap();
        assert_balances(&account, ["6.0000", "0.0000", "6.0000"]);
        assert!(account.is_locked());
    }

    #[test]
    fn locked_account_refuses_withdrawals_but_accepts_deposits() {
        let mut account = account_with("10");
        account.hold(amount("4")).unwrap();
        account.charge_back(amount("4")).unwrap();
        assert_eq!(account.withdraw(amount("1")), Err(AccountError::Locked));
        account.deposit(amount("1")).unwrap();
        assert_balances(&account, ["7.0000", "0.0000", "7.0000"]);
    }

    #[test]
    fn deposit_beyond_the_largest_balance_changes_nothing() {
        let mut account = account_with(MAX);
        assert_eq!(
            account.deposit(amount("0.0001")),
            Err(AccountError::OutOfRange)
        );
        assert_balances(&account, [MAX, "0.0000", MAX]);
    }

    #[test]
    fn deposit_that_would_put_the_total_out_of_range_changes_nothing() {
        let mut account = account_with(MAX);
        account.hold(amount(MAX)).unwrap();
        assert_eq!(account.deposit(amount("1")), Err(AccountError::OutOfRange));
        assert_balances(&account, ["0.0000", MAX, MAX]);
    }
}
