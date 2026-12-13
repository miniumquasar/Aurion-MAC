//! The six UK reference quarters of the Acceptance Addendum v0.6 (B1: UK-01 to UK-05 and
//! UK-01B), driven only through `l4.commands.dispatch` on a vault pinned to UK module version 3,
//! which presents boxes 6 to 9 in whole pounds (AC22). The quarter is moved from 2026 to 2030,
//! the year of the test vault; every amount is the addendum's. The golden files copy the
//! addendum's expected values, never this program's output.

use aurion_l1_ledger::posting::{DateRange, DocumentId, DocumentType, PeriodSelector, TrialBalance};
use aurion_l2_subledger::documents::PriceMode;
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::TrialBalanceArgs;
use aurion_l4_practice::import::{DateFormat, DecimalSeparator, ImportMode};
use aurion_l4_practice::import_opening::{
    BalanceColumns, ImportOpeningBalancesArgs, OpeningImportResult, TrialBalanceCsvImport, TrialBalanceMapping,
};
use serde_json::{Value, json};

use crate::s11_checks::{allocate, bill, box_of, document, draft_of, period_of, sale, settlement};
use crate::uk_checks::{UkLab, on, uk_pack_builder};

/// One quarter: the amounts of the addendum's journals, as typed by a person.
struct Quarter {
    name: &'static str,
    /// The golden file's note: the addendum's description of the case.
    note: &'static str,
    opening: &'static str,
    s1: &'static str,
    s2: &'static str,
    c1: &'static str,
    /// C1 with its VAT: what it takes off S1.
    c1_gross: &'static str,
    p1: &'static str,
    /// B1 settles what C1 leaves of S1; B2 and B3 each settle half of S2; B4 settles P1.
    b1: &'static str,
    b2: &'static str,
    b3_date: &'static str,
    b4: &'static str,
    /// B5: an evidenced direct expense at the standard rate, net.
    b5: &'static str,
    /// P2 or P3: an unpaid bill on the last day, net.
    unpaid_bill: Option<&'static str>,
    /// B6: wages already paid, outside VAT.
    wages: Option<&'static str>,
}

const BASE: Quarter = Quarter {
    name: "uk-01",
    note: "Addendum v0.6 UK-01: the original reference quarter, moved from 2026 to 2030, on UK module version 3.",
    opening: "10000.00",
    s1: "1000.00",
    s2: "500.00",
    c1: "100.00",
    c1_gross: "120.00",
    p1: "400.00",
    b1: "1080.00",
    b2: "300.00",
    b3_date: "2030-07-11",
    b4: "480.00",
    b5: "20.00",
    unpaid_bill: None,
    wages: None,
};

const QUARTERS: [Quarter; 6] = [
    BASE,
    Quarter { name: "uk-02", note: "Addendum v0.6 UK-02: B3 received on 1 October; S2 was tax-pointed in July.", b3_date: "2030-10-01", ..BASE },
    Quarter { name: "uk-03", note: "Addendum v0.6 UK-03: unpaid P2 on 30 September, net 1,200.00 with 240.00 VAT.", unpaid_bill: Some("1200.00"), ..BASE },
    Quarter { name: "uk-04", note: "Addendum v0.6 UK-04: unpaid P3 on 30 September, net 980.00 with 196.00 VAT; a nil return.", unpaid_bill: Some("980.00"), ..BASE },
    Quarter { name: "uk-05", note: "Addendum v0.6 UK-05: 500.00 wages paid as B6, outside VAT and outside box 7.", wages: Some("500.00"), ..BASE },
    Quarter {
        name: "uk-01b",
        note: "Addendum v0.6 UK-01B: the independent matched exercise for Cedar Studio.",
        opening: "8000.00",
        s1: "1300.00",
        s2: "400.00",
        c1: "150.00",
        c1_gross: "180.00",
        p1: "450.00",
        b1: "1380.00",
        b2: "240.00",
        b4: "540.00",
        b5: "30.00",
        ..BASE
    },
];

/// The addendum's account names and the codes of the test vault's chart.
const ACCOUNTS: [(&str, &str); 8] = [
    ("bank", "1000"),
    ("equity", "3000"),
    ("receivables", "1100"),
    ("revenue", "4000"),
    ("output", "2210"),
    ("expense", "5000"),
    ("input", "1210"),
    ("payables", "2000"),
];

/// A BankSpend on 1000 of one line `(account, net, code)`.
fn spend(uk: &mut UkLab, on_date: &str, line: (&str, &str, &str)) -> Result<DocumentId, String> {
    let mut args = uk.draft(DocumentType::BankSpend, PriceMode::Exclusive, on(on_date)?, &[line])?;
    args.draft.bank_account = Some(uk.lab.account("1000")?);
    args.draft.contact_id = None;
    let (draft, _) = uk.preview(&args)?;
    Ok(uk.post(draft)?.document_id)
}

/// A vault with the quarter posted, and the refusal of the unclassified cost (AC21), if any.
fn posted(quarter: &Quarter) -> Result<(UkLab, Option<String>), String> {
    let mut uk = UkLab::with_builder(uk_pack_builder().field("module_version", json!(3)))?;
    uk.lab.at("2030-10-05T09:00:00Z")?;
    // O1: the opening capital, imported as the book's opening balance on the first day.
    let folder = tempfile::tempdir().map_err(|error| format!("no folder: {error}"))?;
    let file = folder.path().join("o1.csv");
    std::fs::write(&file, format!("Account,Debit,Credit\n1000,{0},\n3000,,{0}\n", quarter.opening))
        .map_err(|error| format!("the O1 file: {error}"))?;
    let _: OpeningImportResult = uk.lab.send(
        CommandName::ImportOpeningBalances,
        &ImportOpeningBalancesArgs {
            import: TrialBalanceCsvImport {
                preview_digest: None,
                file_path: file.to_string_lossy().into_owned(),
                mapping: TrialBalanceMapping {
                    has_header: true,
                    account_column: 0,
                    amount: BalanceColumns::DebitCredit { debit: 1, credit: 2 },
                    description_column: None,
                    contact_column: None,
                    reference_column: None,
                    due_date_column: None,
                    date_format: DateFormat::Iso,
                    decimal_separator: DecimalSeparator::Point,
                },
                date: "2030-07-01".parse().map_err(|_| "a date")?,
                narrative: None,
                mode: ImportMode::Commit,
            },
            idempotency_key: aurion_l1_ledger::posting::IdempotencyKey::new("o1").map_err(|_| "a key")?,
        },
    )?;
    let s1 = sale(&mut uk, "2030-07-02", quarter.s1)?;
    let s2 = sale(&mut uk, "2030-07-03", quarter.s2)?;
    let c1 = document(&mut uk, DocumentType::SalesCreditNote, "2030-07-05", ("4000", quarter.c1, "uk.s.std"))?;
    let p1 = bill(&mut uk, "2030-07-06", quarter.p1)?;
    allocate(&mut uk, c1, s1, quarter.c1_gross, "2030-07-05", "c1")?;
    let b1 = settlement(&mut uk, DocumentType::CustomerReceipt, "2030-07-10", quarter.b1)?;
    allocate(&mut uk, b1, s1, quarter.b1, "2030-07-10", "b1")?;
    let b2 = settlement(&mut uk, DocumentType::CustomerReceipt, "2030-07-11", quarter.b2)?;
    allocate(&mut uk, b2, s2, quarter.b2, "2030-07-11", "b2")?;
    let b3 = settlement(&mut uk, DocumentType::CustomerReceipt, quarter.b3_date, quarter.b2)?;
    allocate(&mut uk, b3, s2, quarter.b2, quarter.b3_date, "b3")?;
    let b4 = settlement(&mut uk, DocumentType::SupplierPayment, "2030-07-12", quarter.b4)?;
    allocate(&mut uk, b4, p1, quarter.b4, "2030-07-12", "b4")?;
    spend(&mut uk, "2030-07-13", ("5000", quarter.b5, "uk.p.std"))?;
    if let Some(net) = quarter.unpaid_bill {
        bill(&mut uk, "2030-09-30", net)?;
    }
    // AC21: an unclassified cost is refused until a person chooses its treatment.
    let mut unclassified = None;
    if let Some(paid) = quarter.wages {
        spend(&mut uk, "2030-09-29", ("5000", paid, "uk.p.oos"))?;
        let mut args = uk.draft(DocumentType::BankSpend, PriceMode::Exclusive, on("2030-09-29")?, &[("5000", "75.00", "uk.p.oos")])?;
        args.draft.bank_account = Some(uk.lab.account("1000")?);
        args.draft.contact_id = None;
        args.draft.lines[0].tax_code_id = None;
        unclassified = uk.preview(&args).err();
    }
    Ok((uk, unclassified))
}

fn run(quarter: &Quarter) -> Result<Value, String> {
    let (mut uk, unclassified) = posted(quarter)?;
    let balance: TrialBalance = uk.lab.send(
        CommandName::TrialBalance,
        &TrialBalanceArgs {
            selector: PeriodSelector::Range(DateRange {
                start: "2030-07-01".parse().map_err(|_| "a date")?,
                end: "2030-09-30".parse().map_err(|_| "a date")?,
            }),
        },
    )?;
    let mut accounts = serde_json::Map::new();
    let of = |code: &str| -> Result<i64, String> {
        let id = uk.lab.account(code)?;
        Ok(balance.rows.iter().filter(|row| row.account_id == id).map(|row| row.balance.minor).sum())
    };
    for (name, code) in ACCOUNTS {
        accounts.insert(name.to_owned(), json!(of(code)?));
    }
    let profit = -(of("4000")? + of("5000")?);
    let debits: i64 = balance.rows.iter().map(|row| row.balance.minor.max(0)).sum();
    let credits: i64 = balance.rows.iter().map(|row| (-row.balance.minor).max(0)).sum();

    let period = period_of(&mut uk, "2030-09-30")?;
    let draft = draft_of(&mut uk, &period)?;
    let pence = |text: String| -> Result<i64, String> {
        let digits: String = text.chars().filter(char::is_ascii_digit).collect();
        let value: i64 = digits.parse().map_err(|_| format!("{text} is not an amount"))?;
        Ok(if text.starts_with('-') { -value } else { value })
    };
    let mut low = serde_json::Map::new();
    for id in ["1", "2", "3", "4", "5"] {
        low.insert(id.to_owned(), json!(pence(box_of(&draft, id)?)?));
    }
    let mut high = serde_json::Map::new();
    for id in ["6", "7", "8", "9"] {
        let whole: i64 = box_of(&draft, id)?.parse().map_err(|_| format!("box {id} is not in whole pounds"))?;
        high.insert(id.to_owned(), json!(whole));
    }
    let direction = draft
        .boxes
        .iter()
        .find(|entry| entry.box_id == "5")
        .and_then(|entry| entry.direction.clone());
    Ok(json!({
        "script": quarter.name,
        "note": quarter.note,
        "period": {"start": period.start.to_string(), "end": period.end.to_string()},
        "accounts_pence": accounts,
        "trial_debits_pence": debits,
        "trial_credits_pence": credits,
        "profit_before_tax_pence": profit,
        "box_1_to_5_pence": low,
        "box_5_direction": direction,
        "box_6_to_9_whole_pounds": high,
        "unclassified_cost": unclassified,
    }))
}

/// AC24: the VAT handoff of UK-01. Two books post the same quarter, so their prepared returns
/// carry the same nine figures; only the registration tells them apart. The first handoff file's
/// receipt is uncertain, so a second is written; a file for the other book, another period or
/// another box 1, and a file AURION never wrote, are checked before the retry comes back.
pub fn handoff() -> Result<Value, String> {
    use aurion_l4_practice::commands::vault::SaveVaultSettingArgs;
    use aurion_l4_practice::commands::{ReturnArgs, ReturnDraftView, CheckVatHandoffArgs, VatHandoffView, WriteVatHandoffArgs};
    use aurion_l4_practice::permissions::VaultSettingChange;

    let (mut book, _) = posted(&BASE)?;
    let (mut other, _) = posted(&BASE)?;
    let folder = tempfile::tempdir().map_err(|error| format!("no folder: {error}"))?;
    let path = |name: &str| folder.path().join(name).to_string_lossy().into_owned();
    let id = period_of(&mut book, "2030-09-30")?.statutory_period_id.to_string();
    let other_id = period_of(&mut other, "2030-09-30")?.statutory_period_id.to_string();
    let write = |id: &str, name: &str| WriteVatHandoffArgs { statutory_period_id: id.to_owned(), save_to: path(name) };
    let check = |name: &str| CheckVatHandoffArgs { statutory_period_id: id.clone(), read_from: path(name) };
    let register = |value: &str| SaveVaultSettingArgs {
        change: VaultSettingChange::Setting { key: "vat_registration".to_owned(), value: value.to_owned() },
    };

    let without_registration = book.lab.outcome(CommandName::WriteVatHandoff, &write(&id, "none.json"));
    for (uk, value) in [(&mut book, "GB111111111"), (&mut other, "GB222222222")] {
        let saved = uk.lab.outcome(CommandName::SaveVaultSetting, &register(value));
        if saved != "ok" {
            return Err(format!("the registration was not saved: {saved}"));
        }
    }
    let before_prepare = book.lab.outcome(CommandName::WriteVatHandoff, &write(&id, "early.json"));
    for (uk, id) in [(&mut book, &id), (&mut other, &other_id)] {
        uk.lab.engage()?;
        let _: ReturnDraftView = uk.lab.send(CommandName::PrepareReturn, &ReturnArgs { statutory_period_id: id.clone() })?;
    }
    let first: VatHandoffView = book.lab.send(CommandName::WriteVatHandoff, &write(&id, "first.json"))?;
    let retry: VatHandoffView = book.lab.send(CommandName::WriteVatHandoff, &write(&id, "retry.json"))?;
    let _: VatHandoffView = other.lab.send(CommandName::WriteVatHandoff, &write(&other_id, "other.json"))?;

    let read = |name: &str| -> Result<Value, String> {
        serde_json::from_str(&std::fs::read_to_string(path(name)).map_err(|error| error.to_string())?)
            .map_err(|error| error.to_string())
    };
    let save = |name: &str, value: &Value| std::fs::write(path(name), value.to_string()).map_err(|error| error.to_string());
    let file = read("retry.json")?;
    let mut period = file.clone();
    period["start"] = json!("2030-10-01");
    period["end"] = json!("2030-12-31");
    save("period.json", &period)?;
    let mut changed = file.clone();
    changed["boxes"][0]["value_minor"] = json!(28100);
    save("box.json", &changed)?;
    std::fs::write(path("junk.json"), "VAT 280.00").map_err(|error| error.to_string())?;

    let mut checks = serde_json::Map::new();
    let mut last = None;
    for (name, file) in [
        ("other_client", "other.json"),
        ("wrong_period", "period.json"),
        ("not_a_handoff_file", "junk.json"),
        ("changed_box", "box.json"),
        ("retry", "retry.json"),
    ] {
        let view: VatHandoffView = book.lab.send(CommandName::CheckVatHandoff, &check(file))?;
        checks.insert(name.to_owned(), json!({"state": view.state, "differences": view.differences}));
        last = Some(view);
    }
    let history: Vec<Value> = last
        .ok_or("no check ran")?
        .history
        .iter()
        .map(|event| json!([event.state, event.attempt]))
        .collect();
    let first_file = read("first.json")?;
    Ok(json!({
        "script": "uk-handoff",
        "note": "Acceptance case AC24 on UK-01: two books with the same nine figures, a retried handoff, and files for another client, another period, another box 1 and none at all.",
        "without_registration": without_registration,
        "before_prepare": before_prepare,
        "file": {
            "format": first_file["format"],
            "registration": first_file["registration"],
            "boxes": first_file["boxes"].as_array().map_or(0, Vec::len),
            "notice": first_file["notice"],
        },
        "attempts_written": [first.history.len(), retry.history.len()],
        "checks": checks,
        "history": history,
    }))
}

/// The script of the quarter `name` (`uk-01` … `uk-05`, `uk-01b`).
pub fn quarter(name: &str) -> Result<Value, String> {
    let found = QUARTERS
        .iter()
        .find(|quarter| quarter.name == name)
        .ok_or_else(|| format!("no quarter {name}"))?;
    run(found)
}

#[cfg(test)]
mod tests {
    /// Each quarter equals the addendum's expected values in its golden file.
    #[test]
    fn the_six_reference_quarters_match_the_addendum() {
        for name in ["uk-01", "uk-02", "uk-03", "uk-04", "uk-05", "uk-01b"] {
            let differences = crate::script::run(name).expect("a script");
            assert!(differences.is_empty(), "{name}: {differences:?}");
        }
    }

    /// AC24: the handoff record matches its golden file.
    #[test]
    fn ac24_the_handoff_record_matches_its_golden_file() {
        let differences = crate::script::run("uk-handoff").expect("a script");
        assert!(differences.is_empty(), "{differences:?}");
    }
}
