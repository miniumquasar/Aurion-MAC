//! The scenario of `s05-bills`: two suppliers, a recoverable and an irrecoverable
//! tax code, four supplier bills (one recoverable and one irrecoverable in each
//! price mode), a refused bill, a refused manual journal on AP control, a
//! reversal and the payables open items, all through `l4.commands.dispatch`.
//! The golden file is worked by hand.

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::journal::LineInput;
use aurion_l1_ledger::posting::{
    CommitReceipt, DateRange, DocumentDates, DocumentType, DocumentView, PeriodSelector,
    TrialBalance,
};
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, ContactView, DocumentDraftInput, DocumentPreview, DraftLine,
    PriceMode, RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState, TaxCodeView,
};
use aurion_l2_subledger::ids::{ContactId, DraftId, TaxCodeId};
use aurion_l2_subledger::open_items::{OpenItem, OpenItemQuery, OpenItemSide};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::{
    ListContactsArgs, ListDocumentsArgs, ListOpenItemsArgs, ListTaxCodesArgs, PostDocumentArgs,
    PostManualJournalArgs, PreviewDocumentArgs, ReverseDocumentArgs, SaveAccountArgs,
    SaveContactArgs, SaveDocumentDraftArgs, SaveManualJournalDraftArgs, SaveTaxCodeArgs,
    TrialBalanceArgs,
};
use aurion_money::MoneyText;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value, json};

use super::{date, key, utc};
use crate::compose::FreshLedger;
use crate::test_data::{self, CH};

struct Run {
    fresh: FreshLedger,
    accounts: BTreeMap<String, AccountId>,
}

impl Run {
    fn send<A: Serialize, R: DeserializeOwned>(
        &mut self,
        command: CommandName,
        arguments: &A,
    ) -> Result<R, String> {
        self.fresh
            .dispatch(command, arguments)
            .map_err(|error| format!("{command}: {error}"))
    }

    /// The code a command is refused with.
    fn refused<A: Serialize>(
        &mut self,
        command: CommandName,
        arguments: &A,
    ) -> Result<String, String> {
        match self.fresh.dispatch::<A, Value>(command, arguments) {
            Ok(value) => Err(format!("{command} succeeded with {value}")),
            Err(error) => Ok(error.code().to_owned()),
        }
    }

    fn account(&self, code: &str) -> Result<AccountId, String> {
        self.accounts
            .get(code)
            .copied()
            .ok_or_else(|| format!("account {code} was not saved"))
    }

    fn code_of(&self, id: AccountId) -> String {
        self.accounts
            .iter()
            .find(|(_, a)| **a == id)
            .map_or_else(|| id.to_string(), |(code, _)| code.clone())
    }

    fn bill(
        &self,
        supplier: Option<ContactId>,
        mode: PriceMode,
        due: Option<&str>,
        expense: &str,
        amount: &str,
        code: TaxCodeId,
    ) -> Result<SaveDocumentDraftArgs, String> {
        let mut dates = DocumentDates::on(date("2030-02-03")?);
        dates.received_date = Some(date("2030-02-04")?);
        dates.due_date = due.map(date).transpose()?;
        Ok(SaveDocumentDraftArgs {
            draft: DocumentDraftInput {
                supplier_reference: None,
                bank_account: None,
                to_bank_account: None,
                draft_id: None,
                document_type: DocumentType::PurchaseBill,
                contact_id: supplier,
                dates,
                price_mode: mode,
                narrative: "Bill".to_owned(),
                lines: vec![DraftLine {
                    reference_date_override: None,
                    original_line: None,
                    tracking: Vec::new(),
                    account_id: self.account(expense)?,
                    description: "Goods".to_owned(),
                    amount: MoneyText {
                        text: amount.to_owned(),
                        currency: test_data::CURRENCY.to_owned(),
                    },
                    tax_code_id: Some(code),
                    quantity: None,
                }],
            },
        })
    }

    fn preview(
        &mut self,
        step: &str,
        args: &SaveDocumentDraftArgs,
    ) -> Result<(DraftId, Value), String> {
        let draft: DraftId = self.send(CommandName::SaveDocumentDraft, args)?;
        let preview: DocumentPreview = self.send(
            CommandName::PreviewDocument,
            &PreviewDocumentArgs { draft_id: draft },
        )?;
        let lines: Vec<String> = preview
            .lines
            .iter()
            .map(|l| format!("{} +{} ={}", l.net.text, l.tax.text, l.gross.text))
            .collect();
        let shown = json!({
            "step": step, "lines": lines,
            "net": preview.net_total.text, "tax": preview.tax_total.text, "gross": preview.gross_total.text,
        });
        Ok((draft, shown))
    }

    fn post(
        &mut self,
        step: &str,
        draft: DraftId,
        key_text: &str,
    ) -> Result<(Value, CommitReceipt), String> {
        let receipt: CommitReceipt = self.send(
            CommandName::PostDocument,
            &PostDocumentArgs {
                draft_id: draft,
                idempotency_key: key(key_text)?,
            },
        )?;
        let shown = json!({"step": step, "journal_code": receipt.journal_code, "number": receipt.number, "replayed": receipt.replayed});
        Ok((shown, receipt))
    }

    fn balances(&mut self) -> Result<(Value, i64), String> {
        let selector = PeriodSelector::Range(DateRange {
            start: date("0001-01-01")?,
            end: date("9999-12-31")?,
        });
        let balance: TrialBalance =
            self.send(CommandName::TrialBalance, &TrialBalanceArgs { selector })?;
        let mut shown = Map::new();
        for row in &balance.rows {
            let code = self.code_of(row.account_id);
            if ["2000", "2200", "5000", "6000"].contains(&code.as_str()) {
                shown.insert(code, json!(row.balance.minor.to_string()));
            }
        }
        Ok((Value::Object(shown), balance.total.minor))
    }
}

pub(super) fn s05_bills(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s05-bills"));
    let mut run = Run {
        fresh: FreshLedger::new(utc("2030-01-01T09:00:00Z")?)?,
        accounts: BTreeMap::new(),
    };
    for entry in CH {
        let receipt: MasterDataReceipt = run.send(
            CommandName::SaveAccount,
            &SaveAccountArgs {
                account: entry.input(None),
            },
        )?;
        let id = receipt
            .object_ref
            .strip_prefix("account:")
            .and_then(|id| id.parse().ok())
            .ok_or_else(|| format!("{} was saved as {}", entry.code, receipt.object_ref))?;
        run.accounts.insert(entry.code.to_owned(), id);
    }
    run.fresh.clock.set(utc("2030-02-10T09:00:00Z")?);

    // Master data: two suppliers; T20 is all recoverable, T20N none.
    for name in ["Supplier One", "Supplier Two"] {
        let contact = ContactInput {
            country: None,
            tax_identifier: None,
            tax_identifier_state: Default::default(),
            party_kind: Default::default(),
            contact_id: None,
            name: name.to_owned(),
            state: ContactState::Active,
        };
        let _: MasterDataReceipt =
            run.send(CommandName::SaveContact, &SaveContactArgs { contact })?;
    }
    let tax = run.account("2200")?;
    for (name, recoverable) in [("T20", "100"), ("T20N", "0")] {
        let tax_code = TaxCodeInput {
            cartridge_code: None,
            tax_code_id: None,
            name: name.to_owned(),
            rate: "0.20".to_owned(),
            output_account: tax,
            input_account: tax,
            recoverable_percent: recoverable.to_owned(),
            rounding_mode: RoundingModeName::HalfUp,
            rounding_level: RoundingLevel::Line,
            state: TaxCodeState::Active,
        };
        let _: MasterDataReceipt =
            run.send(CommandName::SaveTaxCode, &SaveTaxCodeArgs { tax_code })?;
    }
    let contacts: Vec<ContactView> = run.send(CommandName::ListContacts, &ListContactsArgs {})?;
    let codes: Vec<TaxCodeView> = run.send(CommandName::ListTaxCodes, &ListTaxCodesArgs {})?;
    let (one, two) = (contacts[0].contact_id, contacts[1].contact_id);
    let (t20, t20n) = (codes[0].tax_code_id, codes[1].tax_code_id);
    let name_of = |id: ContactId| {
        contacts
            .iter()
            .find(|c| c.contact_id == id)
            .map_or_else(String::new, |c| c.name.clone())
    };

    let mut previews = Vec::new();
    let mut posts = Vec::new();
    let mut refusals = Map::new();

    let mut args = run.bill(
        Some(one),
        PriceMode::Exclusive,
        Some("2030-03-01"),
        "5000",
        "100.00",
        t20,
    )?;
    args.draft.supplier_reference = Some("P1-0042".to_owned());
    let (d1, shown) = run.preview("bill 1: exclusive, recoverable 20%", &args)?;
    previews.push(shown);
    let (shown, first) = run.post("bill 1", d1, "bill-1")?;
    posts.push(shown);

    // AC17: bill 1 entered again under the same supplier reference is warned of at preview,
    // never refused; the same amount under another reference is not. Neither is posted.
    let mut duplicate = Map::new();
    for (case, reference) in [("same_reference", " p1-0042 "), ("different_reference", "P1-0043")] {
        args.draft.supplier_reference = Some(reference.to_owned());
        let draft: DraftId = run.send(CommandName::SaveDocumentDraft, &args)?;
        let preview: DocumentPreview =
            run.send(CommandName::PreviewDocument, &PreviewDocumentArgs { draft_id: draft })?;
        duplicate.insert(case.to_owned(), json!(preview.warnings));
    }
    actual.insert("duplicate_bill_warnings".to_owned(), Value::Object(duplicate));

    let args = run.bill(Some(one), PriceMode::Inclusive, None, "6000", "59.99", t20)?;
    let (d2, shown) = run.preview("bill 2: inclusive, recoverable 20%", &args)?;
    previews.push(shown);
    let (shown, second) = run.post("bill 2", d2, "bill-2")?;
    posts.push(shown);

    let args = run.bill(Some(two), PriceMode::Exclusive, None, "5000", "50.00", t20n)?;
    let (d3, shown) = run.preview("bill 3: exclusive, irrecoverable 20%", &args)?;
    previews.push(shown);
    let (shown, third) = run.post("bill 3", d3, "bill-3")?;
    posts.push(shown);

    // A bill without a supplier is refused and takes no number.
    let args = run.bill(None, PriceMode::Exclusive, None, "5000", "10.00", t20)?;
    let orphan: DraftId = run.send(CommandName::SaveDocumentDraft, &args)?;
    refusals.insert(
        "bill_without_supplier".to_owned(),
        json!(run.refused(
            CommandName::PostDocument,
            &PostDocumentArgs {
                draft_id: orphan,
                idempotency_key: key("bill-x")?
            }
        )?),
    );

    let args = run.bill(Some(two), PriceMode::Inclusive, None, "6000", "12.34", t20n)?;
    let (d4, shown) = run.preview("bill 4: inclusive, irrecoverable 20%", &args)?;
    previews.push(shown);
    let (shown, _) = run.post("bill 4, after the refused bill", d4, "bill-4")?;
    posts.push(shown);

    // A manual journal to AP control is rejected by L1.
    let journal = SaveManualJournalDraftArgs {
        draft_id: None,
        date: date("2030-02-05")?,
        adjustment: false,
        lines: vec![
            LineInput {
                account_id: run.account("5000")?,
                amount: MoneyText {
                    text: "100.00".to_owned(),
                    currency: test_data::CURRENCY.to_owned(),
                },
                narrative: None,
            },
            LineInput {
                account_id: run.account("2000")?,
                amount: MoneyText {
                    text: "-100.00".to_owned(),
                    currency: test_data::CURRENCY.to_owned(),
                },
                narrative: None,
            },
        ],
        narrative: "To AP".to_owned(),
    };
    let draft: aurion_l1_ledger::journal::ManualJournalDraftId =
        run.send(CommandName::SaveManualJournalDraft, &journal)?;
    refusals.insert(
        "manual_journal_to_ap_control".to_owned(),
        json!(run.refused(
            CommandName::PostManualJournal,
            &PostManualJournalArgs {
                draft_id: draft,
                idempotency_key: key("mj-ap")?
            }
        )?),
    );

    // The stored roles of the recoverable and the irrecoverable bill.
    let documents: Vec<DocumentView> =
        run.send(CommandName::ListDocuments, &ListDocumentsArgs::default())?;
    let roles = |number: i64| -> Vec<String> {
        documents
            .iter()
            .find(|d| d.journal_code == "PJ" && d.number == number)
            .map(|d| {
                d.intent
                    .tax_components
                    .iter()
                    .map(|c| {
                        format!(
                            "{} {} {}",
                            c.component.role.as_str(),
                            c.component.base_minor,
                            c.component.tax_minor
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    actual.insert(
        "components".to_owned(),
        json!([{"bill": 1, "roles": roles(1)}, {"bill": 3, "roles": roles(3)}]),
    );
    let (balances, total) = run.balances()?;
    actual.insert("balances_after_four_bills_minor".to_owned(), balances);
    let _ = (&first, &third);

    // Reverse bill 2.
    let receipt: CommitReceipt = run.send(
        CommandName::ReverseDocument,
        &ReverseDocumentArgs {
            document_id: second.document_id,
            date: None,
            idempotency_key: key("rev-2")?,
        },
    )?;
    posts.push(json!({"step": "reversal of bill 2", "journal_code": receipt.journal_code, "number": receipt.number, "replayed": receipt.replayed}));

    actual.insert("previews".to_owned(), Value::Array(previews));
    actual.insert("refusals".to_owned(), Value::Object(refusals));
    actual.insert("posts".to_owned(), Value::Array(posts));
    let (balances, after_total) = run.balances()?;
    actual.insert("balances_after_the_reversal_minor".to_owned(), balances);
    let _ = total;
    actual.insert(
        "trial_balance_total".to_owned(),
        json!(after_total.to_string()),
    );

    let query = |contact_id| ListOpenItemsArgs {
        query: OpenItemQuery {
            as_of: None,
            side: OpenItemSide::Payable,
            contact_id,
        },
    };
    let items: Vec<OpenItem> = run.send(CommandName::ListOpenItems, &query(None))?;
    actual.insert(
        "open_items".to_owned(),
        Value::Array(
            items
                .iter()
                .map(|item| {
                    json!({
                        "number": item.number, "supplier": name_of(item.contact_id),
                        "due": item.due_date.map_or_else(|| "none".to_owned(), |d| d.to_string()),
                        "original": item.original.text, "open": item.open.text,
                    })
                })
                .collect(),
        ),
    );
    let of_two: Vec<OpenItem> = run.send(CommandName::ListOpenItems, &query(Some(two)))?;
    actual.insert(
        "open_items_of_supplier_two".to_owned(),
        json!(of_two.iter().map(|i| i.number).collect::<Vec<_>>()),
    );
    let owed: i64 = items
        .iter()
        .map(|i| i.open.text.replace('.', "").parse::<i64>().unwrap_or(0))
        .sum();
    actual.insert("open_items_total_minor".to_owned(), json!(owed.to_string()));
    let ap = {
        let selector = PeriodSelector::Range(DateRange {
            start: date("0001-01-01")?,
            end: date("9999-12-31")?,
        });
        let balance: TrialBalance =
            run.send(CommandName::TrialBalance, &TrialBalanceArgs { selector })?;
        balance
            .rows
            .iter()
            .find(|row| run.code_of(row.account_id) == "2000")
            .map_or(0, |row| -row.balance.minor)
    };
    actual.insert("ap_control_equals_open_items".to_owned(), json!(ap == owed));
    Ok(())
}
