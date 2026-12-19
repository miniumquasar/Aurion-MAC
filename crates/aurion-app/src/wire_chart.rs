//! The wire forms of the chart's account type, flags and analysis classes, each way.

use aurion_l1_ledger::chart;

use crate::wire::{AccountFlag, AccountType, AnalysisClass};

pub(crate) fn account_type_in(value: AccountType) -> chart::AccountType {
    match value {
        AccountType::Asset => chart::AccountType::Asset,
        AccountType::Liability => chart::AccountType::Liability,
        AccountType::Equity => chart::AccountType::Equity,
        AccountType::Income => chart::AccountType::Income,
        AccountType::Expense => chart::AccountType::Expense,
    }
}

pub(crate) fn account_type_out(value: chart::AccountType) -> AccountType {
    match value {
        chart::AccountType::Asset => AccountType::Asset,
        chart::AccountType::Liability => AccountType::Liability,
        chart::AccountType::Equity => AccountType::Equity,
        chart::AccountType::Income => AccountType::Income,
        chart::AccountType::Expense => AccountType::Expense,
    }
}

pub(crate) fn flag_in(value: AccountFlag) -> chart::AccountFlag {
    match value {
        AccountFlag::ControlAr => chart::AccountFlag::ControlAr,
        AccountFlag::ControlAp => chart::AccountFlag::ControlAp,
        AccountFlag::ControlTax => chart::AccountFlag::ControlTax,
        AccountFlag::ControlBank => chart::AccountFlag::ControlBank,
        AccountFlag::Suspense => chart::AccountFlag::Suspense,
        AccountFlag::RetainedEarnings => chart::AccountFlag::RetainedEarnings,
        AccountFlag::RestrictedEquity => chart::AccountFlag::RestrictedEquity,
    }
}

pub(crate) fn flag_out(value: chart::AccountFlag) -> AccountFlag {
    match value {
        chart::AccountFlag::ControlAr => AccountFlag::ControlAr,
        chart::AccountFlag::ControlAp => AccountFlag::ControlAp,
        chart::AccountFlag::ControlTax => AccountFlag::ControlTax,
        chart::AccountFlag::ControlBank => AccountFlag::ControlBank,
        chart::AccountFlag::Suspense => AccountFlag::Suspense,
        chart::AccountFlag::RetainedEarnings => AccountFlag::RetainedEarnings,
        chart::AccountFlag::RestrictedEquity => AccountFlag::RestrictedEquity,
    }
}

pub(crate) fn class_in(value: AnalysisClass) -> chart::AnalysisClass {
    match value {
        AnalysisClass::Cash => chart::AnalysisClass::Cash,
        AnalysisClass::TradeReceivables => chart::AnalysisClass::TradeReceivables,
        AnalysisClass::Inventory => chart::AnalysisClass::Inventory,
        AnalysisClass::OtherCurrentAssets => chart::AnalysisClass::OtherCurrentAssets,
        AnalysisClass::NonCurrentAssets => chart::AnalysisClass::NonCurrentAssets,
        AnalysisClass::TradePayables => chart::AnalysisClass::TradePayables,
        AnalysisClass::OtherCurrentLiabilities => chart::AnalysisClass::OtherCurrentLiabilities,
        AnalysisClass::NonCurrentLiabilities => chart::AnalysisClass::NonCurrentLiabilities,
        AnalysisClass::Equity => chart::AnalysisClass::Equity,
        AnalysisClass::Revenue => chart::AnalysisClass::Revenue,
        AnalysisClass::CostOfSales => chart::AnalysisClass::CostOfSales,
        AnalysisClass::OperatingExpenses => chart::AnalysisClass::OperatingExpenses,
        AnalysisClass::FinanceCosts => chart::AnalysisClass::FinanceCosts,
        AnalysisClass::TaxExpense => chart::AnalysisClass::TaxExpense,
        AnalysisClass::OtherIncome => chart::AnalysisClass::OtherIncome,
    }
}

pub(crate) fn class_out(value: chart::AnalysisClass) -> AnalysisClass {
    match value {
        chart::AnalysisClass::Cash => AnalysisClass::Cash,
        chart::AnalysisClass::TradeReceivables => AnalysisClass::TradeReceivables,
        chart::AnalysisClass::Inventory => AnalysisClass::Inventory,
        chart::AnalysisClass::OtherCurrentAssets => AnalysisClass::OtherCurrentAssets,
        chart::AnalysisClass::NonCurrentAssets => AnalysisClass::NonCurrentAssets,
        chart::AnalysisClass::TradePayables => AnalysisClass::TradePayables,
        chart::AnalysisClass::OtherCurrentLiabilities => AnalysisClass::OtherCurrentLiabilities,
        chart::AnalysisClass::NonCurrentLiabilities => AnalysisClass::NonCurrentLiabilities,
        chart::AnalysisClass::Equity => AnalysisClass::Equity,
        chart::AnalysisClass::Revenue => AnalysisClass::Revenue,
        chart::AnalysisClass::CostOfSales => AnalysisClass::CostOfSales,
        chart::AnalysisClass::OperatingExpenses => AnalysisClass::OperatingExpenses,
        chart::AnalysisClass::FinanceCosts => AnalysisClass::FinanceCosts,
        chart::AnalysisClass::TaxExpense => AnalysisClass::TaxExpense,
        chart::AnalysisClass::OtherIncome => AnalysisClass::OtherIncome,
    }
}
