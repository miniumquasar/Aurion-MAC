//! The test data of 07_INVARIANTS.md section 3 that the S01 scripts and
//! selfcheck rows share: the chart CH and the manual-journal set JS.
//! Amounts are decimal text in GBP: positive is debit, negative is credit.

use std::collections::BTreeSet;

use aurion_l1_ledger::chart::{AccountFlag, AccountId, AccountInput, AccountType};

/// One account of CH.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ChartEntry {
    /// The account code.
    pub code: &'static str,
    /// The account name.
    pub name: &'static str,
    /// The account type.
    pub account_type: AccountType,
    /// Its one flag, if any.
    pub flag: Option<AccountFlag>,
}

const fn account(
    code: &'static str,
    name: &'static str,
    account_type: AccountType,
    flag: Option<AccountFlag>,
) -> ChartEntry {
    ChartEntry {
        code,
        name,
        account_type,
        flag,
    }
}

/// CH, in the order it is saved: every account active, with no analysis
/// class.
pub const CH: &[ChartEntry] = &[
    account(
        "1000",
        "Bank",
        AccountType::Asset,
        Some(AccountFlag::ControlBank),
    ),
    account("1010", "Cash", AccountType::Asset, None),
    account(
        "1100",
        "Receivables",
        AccountType::Asset,
        Some(AccountFlag::ControlAr),
    ),
    account(
        "2000",
        "Payables",
        AccountType::Liability,
        Some(AccountFlag::ControlAp),
    ),
    account(
        "2200",
        "Tax",
        AccountType::Liability,
        Some(AccountFlag::ControlTax),
    ),
    account(
        "2210",
        "Deferred tax",
        AccountType::Liability,
        Some(AccountFlag::ControlTax),
    ),
    account(
        "3000",
        "Capital",
        AccountType::Equity,
        Some(AccountFlag::RestrictedEquity),
    ),
    account(
        "3100",
        "Retained earnings",
        AccountType::Equity,
        Some(AccountFlag::RetainedEarnings),
    ),
    account("4000", "Sales", AccountType::Income, None),
    account("5000", "Purchases", AccountType::Expense, None),
    account("6000", "Rent", AccountType::Expense, None),
];

/// The CH entry with `code`.
pub fn ch_entry(code: &str) -> Option<&'static ChartEntry> {
    CH.iter().find(|entry| entry.code == code)
}

impl ChartEntry {
    /// The input that saves this account: a new one when `account_id` is
    /// absent, else a new version of that account.
    pub fn input(&self, account_id: Option<AccountId>) -> AccountInput {
        AccountInput {
            account_id,
            code: self.code.to_owned(),
            name: self.name.to_owned(),
            alt_name: None,
            account_type: self.account_type,
            flags: self.flag.into_iter().collect::<BTreeSet<_>>(),
            analysis_class: None,
            active: true,
        }
    }
}

/// One manual journal of JS.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct JournalEntry {
    /// Its name in 07: `J1`, `J2`, `J3`.
    pub name: &'static str,
    /// The accounting date.
    pub date: &'static str,
    /// The lines: account code and signed amount.
    pub lines: &'static [(&'static str, &'static str)],
}

/// J1 2030-01-05: Dr 1010 500000, Cr 3000 500000.
pub const J1: JournalEntry = JournalEntry {
    name: "J1",
    date: "2030-01-05",
    lines: &[("1010", "5000.00"), ("3000", "-5000.00")],
};

/// J2 2030-01-15: Dr 6000 120000, Cr 1010 120000.
pub const J2: JournalEntry = JournalEntry {
    name: "J2",
    date: "2030-01-15",
    lines: &[("6000", "1200.00"), ("1010", "-1200.00")],
};

/// J3 2030-01-20: Dr 1010 300000, Cr 4000 300000.
pub const J3: JournalEntry = JournalEntry {
    name: "J3",
    date: "2030-01-20",
    lines: &[("1010", "3000.00"), ("4000", "-3000.00")],
};

/// The base currency of every amount above.
pub const CURRENCY: &str = "GBP";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ch_has_the_eleven_accounts_of_07_in_code_order() {
        let codes: Vec<&str> = CH.iter().map(|entry| entry.code).collect();
        assert_eq!(
            codes,
            [
                "1000", "1010", "1100", "2000", "2200", "2210", "3000", "3100", "4000", "5000",
                "6000"
            ]
        );
        assert_eq!(ch_entry("6000").map(|entry| entry.name), Some("Rent"));
        let input = ch_entry("1000").expect("1000").input(None);
        assert_eq!(input.flags.len(), 1);
        assert!(input.active);
    }

    #[test]
    fn every_journal_of_js_names_accounts_of_ch() {
        for journal in [J1, J2, J3] {
            for (code, _) in journal.lines {
                assert!(ch_entry(code).is_some(), "{} {code}", journal.name);
            }
        }
    }
}
