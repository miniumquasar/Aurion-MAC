//! The checks of S11 on UK cash accounting: a vault pinned to a UK pack that names module
//! version 2, driven only through `l4.commands.dispatch`. Every expected value is worked by
//! hand from 06_CARTRIDGE_CONTRACT.md (UK-G19, UK-G20) and 07_INVARIANTS.md (INV-S11).

use aurion_l1_ledger::posting::{DocumentDates, DocumentId, DocumentType};
use aurion_l2_subledger::documents::{DocumentDraftInput, DraftLine, PriceMode};
use aurion_l2_subledger::ids::DraftId;
use aurion_l2_subledger::open_items::{AllocationInput, AllocationReceipt};
use aurion_l4_practice::commands::args::{AllocateArgs, SaveDocumentDraftArgs};
use aurion_l4_practice::commands::{CommandName, DocumentTaxView};
use aurion_money::MoneyText;
use serde_json::json;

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

/// A customer receipt of `amount` dated `on_date`, posted.
pub(crate) fn receipt(uk: &mut UkLab, on_date: &str, amount: &str) -> Result<DocumentId, String> {
    let draft = SaveDocumentDraftArgs {
        draft: DocumentDraftInput {
            draft_id: None,
            document_type: DocumentType::CustomerReceipt,
            contact_id: Some(uk.customer),
            bank_account: Some(uk.lab.account("1000")?),
            to_bank_account: None,
            dates: on(on_date)?,
            price_mode: PriceMode::Exclusive,
            narrative: "Receipt".to_owned(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                account_id: uk.lab.account("1100")?,
                description: "Receipt".to_owned(),
                amount: money(amount),
                tax_code_id: None,
            }],
        },
    };
    let draft_id: DraftId = uk.lab.send(CommandName::SaveDocumentDraft, &draft)?;
    let posted = uk.post(draft_id)?;
    Ok(posted.document_id)
}

pub(crate) fn allocate(
    uk: &mut UkLab,
    from: DocumentId,
    to: DocumentId,
    amount: &str,
    on_date: &str,
    key: &str,
) -> Result<AllocationReceipt, String> {
    uk.lab.send(
        CommandName::Allocate,
        &AllocateArgs {
            allocation: AllocationInput {
                from,
                to,
                amount: money(amount),
                date: on_date
                    .parse()
                    .map_err(|error| format!("{on_date} is not a date: {error}"))?,
            },
            idempotency_key: aurion_l1_ledger::posting::IdempotencyKey::new(key)
                .map_err(|error| format!("a bad key: {error}"))?,
        },
    )
}

/// The invoice of UK-G19: net 1,000.00 at the standard rate, dated 2030-02-01.
pub(crate) fn g19_invoice(uk: &mut UkLab) -> Result<DocumentId, String> {
    let args = uk.draft(
        DocumentType::SalesInvoice,
        PriceMode::Exclusive,
        DocumentDates::on(
            "2030-02-01"
                .parse()
                .map_err(|error| format!("a bad date: {error}"))?,
        ),
        &[("4000", "1000.00", "uk.s.std")],
    )?;
    let (draft, _) = uk.preview(&args)?;
    Ok(uk.post(draft)?.document_id)
}

pub(crate) fn tax(uk: &mut UkLab, document: DocumentId) -> Result<DocumentTaxView, String> {
    uk.tax_of(document)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// UK-G19: cash; invoice net 1,000.00, VAT 200.00, gross 1,200.00; a receipt of 780.00
    /// is allocated, then the balance 420.00. The tax released is 130.00 (65 percent), then
    /// 70.00; the base 650.00, then 350.00.
    #[test]
    fn uk_g19_a_cash_invoice_releases_its_share_of_base_and_tax() {
        let mut uk = module_two_lab().expect("a lab");
        assert_eq!(uk.setting("vat.scheme", "cash"), "ok");
        let invoice = g19_invoice(&mut uk).expect("posts");
        let stored = tax(&mut uk, invoice).expect("tax");
        assert_eq!(stored.module_versions, vec!["uk:2".to_owned()]);
        assert_eq!(stored.components.len(), 1);
        assert_eq!(stored.components[0].role, "DeferredOutput");
        assert_eq!(stored.components[0].tax, "200.00");
        let first = receipt(&mut uk, "2030-02-10", "780.00").expect("receipt");
        let second = receipt(&mut uk, "2030-02-20", "420.00").expect("receipt");
        let one = allocate(&mut uk, first, invoice, "780.00", "2030-02-10", "alloc-1").expect("allocates");
        let release = one.tax_release.expect("a release");
        let released = tax(&mut uk, release.document_id).expect("tax");
        assert_eq!(released.components.len(), 1);
        assert_eq!(
            (released.components[0].role.as_str(), released.components[0].base.as_str(), released.components[0].tax.as_str()),
            ("Output", "650.00", "130.00")
        );
        assert_eq!(released.components[0].rule_version_ids, stored.components[0].rule_version_ids);
        let two = allocate(&mut uk, second, invoice, "420.00", "2030-02-20", "alloc-2").expect("allocates");
        let release = two.tax_release.expect("a release");
        let released = tax(&mut uk, release.document_id).expect("tax");
        assert_eq!(
            (released.components[0].base.as_str(), released.components[0].tax.as_str()),
            ("350.00", "70.00")
        );
    }
}
