//! The checks of S11 on UK cash accounting and the VAT return draft: a vault pinned to a UK
//! pack that names module version 2, driven only through `l4.commands.dispatch`. Every
//! expected value is worked by hand (06_CARTRIDGE_CONTRACT.md UK-G12, G19; 07_INVARIANTS.md
//! INV-S11) in the golden files of the scripts, never from the program's output.

use aurion_l1_ledger::period::{StatutoryPeriodState, StatutoryPeriodView};
use aurion_l1_ledger::posting::{DocumentId, DocumentType, IdempotencyKey};
use aurion_l2_subledger::documents::{DocumentDraftInput, DraftLine, PriceMode};
use aurion_l2_subledger::ids::DraftId;
use aurion_l2_subledger::open_items::{AllocationInput, AllocationReceipt};
use aurion_l4_practice::commands::args::{
    AllocateArgs, DefineStatutoryPeriodArgs, ListStatutoryPeriodsArgs, ReverseDocumentArgs,
    SaveDocumentDraftArgs, SetLockDateArgs, TransitionStatutoryPeriodArgs, UnallocateArgs,
};
use aurion_l4_practice::commands::{CommandName, DocumentTaxView, ReturnArgs, ReturnDraftView};
use aurion_money::MoneyText;
use serde_json::{Value, json};

use crate::uk_checks::{UkLab, on, uk_pack_builder};

/// The UK pack naming module version 2.
pub(crate) fn module_two_lab() -> Result<UkLab, String> {
    UkLab::with_builder(uk_pack_builder().field("module_version", json!(2)))
}

fn money(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: crate::test_data::CURRENCY.to_owned(),
    }
}

fn date_of(text: &str) -> Result<aurion_l1_ledger::Date, String> {
    text.parse()
        .map_err(|error| format!("{text} is not a date: {error}"))
}

fn key(text: &str) -> Result<IdempotencyKey, String> {
    IdempotencyKey::new(text).map_err(|error| format!("a bad key: {error}"))
}

/// A customer receipt or a supplier payment of `amount` dated `on_date`, posted.
pub(crate) fn settlement(
    uk: &mut UkLab,
    kind: DocumentType,
    on_date: &str,
    amount: &str,
) -> Result<DocumentId, String> {
    Ok(settlement_receipt(uk, kind, on_date, amount)?.document_id)
}

/// Like [`settlement`], with the receipt of the commit (its journal and number).
pub(crate) fn settlement_receipt(
    uk: &mut UkLab,
    kind: DocumentType,
    on_date: &str,
    amount: &str,
) -> Result<aurion_l1_ledger::posting::CommitReceipt, String> {
    let (who, counter) = if kind == DocumentType::CustomerReceipt {
        (uk.customer, "1100")
    } else {
        (uk.supplier, "2000")
    };
    let draft = SaveDocumentDraftArgs {
        draft: DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: kind,
            contact_id: Some(who),
            bank_account: Some(uk.lab.account("1000")?),
            to_bank_account: None,
            dates: on(on_date)?,
            price_mode: PriceMode::Exclusive,
            narrative: "Settlement".to_owned(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: uk.lab.account(counter)?,
                description: "Settlement".to_owned(),
                amount: money(amount),
                tax_code_id: None,
                quantity: None,
            }],
        },
    };
    let draft_id: DraftId = uk.lab.send(CommandName::SaveDocumentDraft, &draft)?;
    uk.post(draft_id)
}

fn receipt(uk: &mut UkLab, on_date: &str, amount: &str) -> Result<DocumentId, String> {
    settlement(uk, DocumentType::CustomerReceipt, on_date, amount)
}

pub(crate) fn allocate(
    uk: &mut UkLab,
    from: DocumentId,
    to: DocumentId,
    amount: &str,
    on_date: &str,
    key_text: &str,
) -> Result<AllocationReceipt, String> {
    uk.lab.send(
        CommandName::Allocate,
        &AllocateArgs {
            allocation: AllocationInput {
                from_line: None,
                to_line: None,
                from,
                to,
                amount: money(amount),
                date: date_of(on_date)?,
            },
            idempotency_key: key(key_text)?,
        },
    )
}

/// A posted document of `kind`, one line `(account, amount, code)`, dated `on_date`.
pub(crate) fn document(
    uk: &mut UkLab,
    kind: DocumentType,
    on_date: &str,
    line: (&str, &str, &str),
) -> Result<DocumentId, String> {
    let args = uk.draft(kind, PriceMode::Exclusive, on(on_date)?, &[line])?;
    let (draft, _) = uk.preview(&args)?;
    Ok(uk.post(draft)?.document_id)
}

pub(crate) fn sale(uk: &mut UkLab, on_date: &str, net: &str) -> Result<DocumentId, String> {
    document(uk, DocumentType::SalesInvoice, on_date, ("4000", net, "uk.s.std"))
}

pub(crate) fn bill(uk: &mut UkLab, on_date: &str, net: &str) -> Result<DocumentId, String> {
    document(uk, DocumentType::PurchaseBill, on_date, ("5000", net, "uk.p.std"))
}

pub(crate) fn period_of(uk: &mut UkLab, day: &str) -> Result<StatutoryPeriodView, String> {
    let views: Vec<StatutoryPeriodView> = uk.lab.send(
        CommandName::ListStatutoryPeriods,
        &ListStatutoryPeriodsArgs {
            obligation: Some("uk.vat_return".to_owned()),
            containing: Some(date_of(day)?),
            state: None,
        },
    )?;
    views
        .into_iter()
        .next()
        .ok_or_else(|| format!("no VAT return period holds {day}"))
}

pub(crate) fn draft_of(uk: &mut UkLab, period: &StatutoryPeriodView) -> Result<ReturnDraftView, String> {
    uk.lab.send(
        CommandName::GetReturnDraft,
        &ReturnArgs {
            statutory_period_id: period.statutory_period_id.to_string(),
        },
    )
}

pub(crate) fn box_of(draft: &ReturnDraftView, id: &str) -> Result<String, String> {
    draft
        .boxes
        .iter()
        .find(|entry| entry.box_id == id)
        .map(|entry| entry.value.clone())
        .ok_or_else(|| format!("no box {id}"))
}

fn minor_of(text: &str) -> Result<i64, String> {
    let negative = text.starts_with('-');
    let digits: String = text.chars().filter(char::is_ascii_digit).collect();
    let value: i64 = digits.parse().map_err(|_| format!("{text} is not an amount"))?;
    Ok(if negative { -value } else { value })
}

fn cash_lab() -> Result<UkLab, String> {
    let mut uk = module_two_lab()?;
    let answer = uk.setting("vat.scheme", "cash");
    if answer != "ok" {
        return Err(format!("the scheme was not set: {answer}"));
    }
    Ok(uk)
}

pub(crate) fn released(uk: &mut UkLab, made: &AllocationReceipt) -> Result<Value, String> {
    let release = made.tax_release.as_ref().ok_or("no release was posted")?;
    let view: DocumentTaxView = uk.tax_of(release.document_id)?;
    let component = view.components.first().ok_or("a release with no component")?;
    Ok(json!({"base": component.base, "tax": component.tax}))
}

/// `s11-tax-release`: the steps of INV-S11 on a UK cash invoice, in pence.
pub fn tax_release_steps() -> Result<Value, String> {
    let mut uk = cash_lab()?;
    let invoice = sale(&mut uk, "2030-02-01", "100.00")?;
    let a = receipt(&mut uk, "2030-02-10", "40.00")?;
    let b = receipt(&mut uk, "2030-02-20", "40.00")?;
    let c = receipt(&mut uk, "2030-04-10", "40.00")?;
    let mut steps = Vec::new();
    let mut base = 0_i64;
    let mut tax = 0_i64;
    let mut record = |steps: &mut Vec<Value>, name: &str, view: Value| -> Result<(), String> {
        base += minor_of(view["base"].as_str().unwrap_or("0"))?;
        tax += minor_of(view["tax"].as_str().unwrap_or("0"))?;
        let mut step = view;
        step["step"] = json!(name);
        steps.push(step);
        Ok(())
    };
    let one = allocate(&mut uk, a, invoice, "40.00", "2030-02-10", "r-1")?;
    let view = released(&mut uk, &one)?;
    record(&mut steps, "allocate A 40.00 on 2030-02-10", view)?;
    let two = allocate(&mut uk, b, invoice, "40.00", "2030-02-20", "r-2")?;
    let view = released(&mut uk, &two)?;
    record(&mut steps, "allocate B 40.00 on 2030-02-20", view)?;
    uk.lab.at("2030-02-25T09:00:00Z")?;
    let three: AllocationReceipt = uk.lab.send(
        CommandName::Unallocate,
        &UnallocateArgs {
            allocation_id: two.allocation_id,
            idempotency_key: key("r-3")?,
        },
    )?;
    let view = released(&mut uk, &three)?;
    record(&mut steps, "un-allocate B on 2030-02-25", view)?;
    let four = allocate(&mut uk, b, invoice, "40.00", "2030-02-26", "r-4")?;
    let view = released(&mut uk, &four)?;
    record(&mut steps, "allocate B again 40.00 on 2030-02-26", view)?;
    let five = allocate(&mut uk, c, invoice, "40.00", "2030-04-10", "r-5")?;
    let view = released(&mut uk, &five)?;
    record(&mut steps, "allocate C 40.00 on 2030-04-10", view)?;
    let refused = uk.lab.outcome(
        CommandName::Allocate,
        &AllocateArgs {
            allocation: AllocationInput {
                from_line: None,
                to_line: None,
                from: c,
                to: invoice,
                amount: money("0.01"),
                date: date_of("2030-04-10")?,
            },
            idempotency_key: key("r-6")?,
        },
    );
    steps.push(json!({"step": "allocate one more penny", "refused": refused}));
    let release = five.tax_release.as_ref().ok_or("no release was posted")?;
    let first = one.tax_release.as_ref().ok_or("no release was posted")?;
    let _ = release;
    let refused = uk.lab.outcome(
        CommandName::ReverseDocument,
        &ReverseDocumentArgs {
            document_id: first.document_id,
            date: None,
            idempotency_key: key("r-7")?,
        },
    );
    steps.push(json!({"step": "reverse the first release", "refused": refused}));
    let text = |minor: i64| {
        let sign = if minor < 0 { "-" } else { "" };
        format!("{sign}{}.{:02}", minor.abs() / 100, minor.abs() % 100)
    };
    Ok(json!({
        "script": "s11-tax-release",
        "note": "UK cash scheme, SI net 100.00 at the standard rate, tax 20.00, gross 120.00; receipts of 40.00. Worked by hand: released to date = round(total x paid / 120.00), half up.",
        "steps": steps,
        "released_total": {"base": text(base), "tax": text(tax)},
    }))
}

fn boxes_of(draft: &ReturnDraftView, ids: &[&str]) -> Result<Value, String> {
    let mut boxes = serde_json::Map::new();
    for id in ids {
        boxes.insert((*id).to_owned(), json!(box_of(draft, id)?));
    }
    Ok(Value::Object(boxes))
}

fn direction(draft: &ReturnDraftView) -> Option<String> {
    draft
        .boxes
        .iter()
        .find(|entry| entry.box_id == "5")
        .and_then(|entry| entry.direction.clone())
}

fn drill_count(draft: &ReturnDraftView, id: &str) -> usize {
    draft
        .boxes
        .iter()
        .find(|entry| entry.box_id == id)
        .map_or(0, |entry| entry.drill.len())
}

/// `s11-uk-return-standard`.
pub fn return_standard() -> Result<Value, String> {
    let mut uk = module_two_lab()?;
    sale(&mut uk, "2030-02-01", "1000.00")?;
    bill(&mut uk, "2030-02-05", "400.00")?;
    document(
        &mut uk,
        DocumentType::SalesCreditNote,
        "2030-02-12",
        ("4000", "100.00", "uk.s.std"),
    )?;
    let period = period_of(&mut uk, "2030-02-15")?;
    let draft = draft_of(&mut uk, &period)?;
    Ok(json!({
        "script": "s11-uk-return-standard",
        "note": "Standard scheme, period 2030-01-01 to 2030-03-31. Sale net 1000.00 (VAT 200.00), purchase net 400.00 (VAT 80.00), credit note to a customer net 100.00 (VAT 20.00). Worked by hand from 06 UK Statutory reports.",
        "boxes": boxes_of(&draft, &["1", "2", "3", "4", "5", "6", "7", "8", "9"])?,
        "box5_direction": direction(&draft),
        "omitted": draft.omitted,
        "drill": {"1": drill_count(&draft, "1"), "4": drill_count(&draft, "4")},
    }))
}

/// `s11-uk-return-cash`.
pub fn return_cash() -> Result<Value, String> {
    let mut uk = cash_lab()?;
    let invoice = sale(&mut uk, "2030-02-01", "1000.00")?;
    let purchase = bill(&mut uk, "2030-02-05", "400.00")?;
    let received = receipt(&mut uk, "2030-02-10", "780.00")?;
    let paid = settlement(&mut uk, DocumentType::SupplierPayment, "2030-02-15", "240.00")?;
    allocate(&mut uk, received, invoice, "780.00", "2030-02-10", "c-1")?;
    allocate(&mut uk, paid, purchase, "240.00", "2030-02-15", "c-2")?;
    let period = period_of(&mut uk, "2030-02-15")?;
    let draft = draft_of(&mut uk, &period)?;
    Ok(json!({
        "script": "s11-uk-return-cash",
        "note": "Cash scheme, period 2030-01-01 to 2030-03-31 (UK-G12 shape). Sale net 1000.00 (VAT 200.00, gross 1200.00) part-paid by a receipt of 780.00 (65 percent); purchase net 400.00 (VAT 80.00, gross 480.00) part-paid by a payment of 240.00 (50 percent). Boxes follow released amounts only.",
        "boxes": boxes_of(&draft, &["1", "3", "4", "5", "6", "7"])?,
        "box5_direction": direction(&draft),
    }))
}

/// `s11-late-document`.
pub fn late_document() -> Result<Value, String> {
    let mut uk = cash_lab()?;
    uk.lab.engage()?;
    let invoice = sale(&mut uk, "2030-02-01", "1000.00")?;
    let received = receipt(&mut uk, "2030-02-10", "780.00")?;
    let first = period_of(&mut uk, "2030-02-15")?;
    let before = box_of(&draft_of(&mut uk, &first)?, "1")?;
    uk.lab.at("2030-04-01T09:00:00Z")?;
    let _: StatutoryPeriodState = uk.lab.send(
        CommandName::TransitionStatutoryPeriod,
        &TransitionStatutoryPeriodArgs {
            statutory_period_id: first.statutory_period_id,
            to: StatutoryPeriodState::Finalised,
            reason: None,
        },
    )?;
    let _: Value = uk.lab.send(
        CommandName::SetLockDate,
        &SetLockDateArgs {
            date: date_of("2030-03-31")?,
            reason: None,
            passphrase: None,
        },
    )?;
    uk.lab.at("2030-04-05T09:00:00Z")?;
    allocate(&mut uk, received, invoice, "780.00", "2030-04-05", "l-1")?;
    let after_first = draft_of(&mut uk, &first)?;
    let second = period_of(&mut uk, "2030-04-15")?;
    let after_second = draft_of(&mut uk, &second)?;
    Ok(json!({
        "script": "s11-late-document",
        "note": "Cash scheme. Sale net 1000.00 dated 2030-02-01; receipt 780.00 dated 2030-02-10. The first quarter is Finalised and the lock date is 2030-03-31. The receipt is allocated on 2030-04-05: the release has reference date 2030-02-10 in a Finalised period, so the cartridge routes it to the next open period (2030-04-01 to 2030-06-30).",
        "first_quarter_box1_before": before,
        "first_quarter_box1_after": box_of(&after_first, "1")?,
        "second_quarter_box1_after": box_of(&after_second, "1")?,
        "second_quarter_box6_after": box_of(&after_second, "6")?,
        "second_quarter_unresolved": after_second.notes.iter().filter(|note| note.starts_with("Unresolved")).collect::<Vec<_>>(),
        "first_quarter_unresolved": after_first.notes.iter().filter(|note| note.starts_with("Unresolved")).collect::<Vec<_>>(),
    }))
}

fn state_of(uk: &mut UkLab, day: &str) -> Result<String, String> {
    Ok(match period_of(uk, day)?.state {
        StatutoryPeriodState::Open => "open",
        StatutoryPeriodState::Prepared => "prepared",
        StatutoryPeriodState::Finalised => "finalised",
    }
    .to_owned())
}

/// `s11-prepare-return`.
pub fn prepare_return() -> Result<Value, String> {
    let mut uk = module_two_lab()?;
    uk.lab.engage()?;
    sale(&mut uk, "2030-02-01", "1000.00")?;
    let period = period_of(&mut uk, "2030-02-15")?;
    let args = ReturnArgs {
        statutory_period_id: period.statutory_period_id.to_string(),
    };
    let mut steps = Vec::new();
    let _: ReturnDraftView = uk.lab.send(CommandName::PrepareReturn, &args)?;
    steps.push(json!({"step": "prepare the first quarter", "state_after": state_of(&mut uk, "2030-02-15")?}));
    let refused = uk.lab.outcome(CommandName::PrepareReturn, &args);
    steps.push(json!({"step": "prepare it again", "refused": refused, "state_after": state_of(&mut uk, "2030-02-15")?}));
    bill(&mut uk, "2030-02-20", "100.00")?;
    steps.push(json!({"step": "a tax-affecting bill lands in it", "state_after": state_of(&mut uk, "2030-02-15")?}));
    let _: Value = uk.lab.send(
        CommandName::DefineStatutoryPeriod,
        &DefineStatutoryPeriodArgs {
            obligation: "uk.vat_return".to_owned(),
            code: "2020-12".to_owned(),
            start: date_of("2020-10-01")?,
            end: date_of("2020-12-31")?,
        },
    )?;
    let old = period_of(&mut uk, "2020-11-15")?;
    let refused = uk.lab.outcome(
        CommandName::PrepareReturn,
        &ReturnArgs {
            statutory_period_id: old.statutory_period_id.to_string(),
        },
    );
    steps.push(json!({
        "step": "a period that ended before the layout began (2020-10-01 to 2020-12-31)",
        "refused": refused,
        "state_after": state_of(&mut uk, "2020-11-15")?,
    }));
    Ok(json!({
        "script": "s11-prepare-return",
        "note": "Preparing writes the draft and the Prepared state together or not at all.",
        "steps": steps,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UK-G19: cash; invoice net 1,000.00, VAT 200.00, gross 1,200.00; a receipt of 780.00
    /// is allocated, then the balance 420.00. The tax released is 130.00 (65 percent), then
    /// 70.00; the base 650.00, then 350.00.
    #[test]
    fn uk_g19_a_cash_invoice_releases_its_share_of_base_and_tax() {
        let mut uk = cash_lab().expect("a lab");
        let invoice = sale(&mut uk, "2030-02-01", "1000.00").expect("posts");
        let stored = uk.tax_of(invoice).expect("tax");
        assert_eq!(stored.module_versions, vec!["uk:2".to_owned()]);
        assert_eq!(stored.components.len(), 1);
        assert_eq!(stored.components[0].role, "DeferredOutput");
        assert_eq!(stored.components[0].tax, "200.00");
        let first = receipt(&mut uk, "2030-02-10", "780.00").expect("receipt");
        let second = receipt(&mut uk, "2030-02-20", "420.00").expect("receipt");
        let one = allocate(&mut uk, first, invoice, "780.00", "2030-02-10", "alloc-1").expect("allocates");
        let view = released(&mut uk, &one).expect("a release");
        assert_eq!((view["base"].as_str(), view["tax"].as_str()), (Some("650.00"), Some("130.00")));
        let two = allocate(&mut uk, second, invoice, "420.00", "2030-02-20", "alloc-2").expect("allocates");
        let view = released(&mut uk, &two).expect("a release");
        assert_eq!((view["base"].as_str(), view["tax"].as_str()), (Some("350.00"), Some("70.00")));
    }

    /// Each script's value equals its hand-worked golden file.
    #[test]
    fn the_scripts_match_their_golden_files() {
        for name in [
            "s11-tax-release",
            "s11-uk-return-standard",
            "s11-uk-return-cash",
            "s11-late-document",
            "s11-prepare-return",
        ] {
            let differences = crate::script::run(name).expect("a script");
            assert!(differences.is_empty(), "{name}: {differences:?}");
        }
    }
}
