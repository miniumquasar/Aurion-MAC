//! The scenario of `s06-settle`: two invoices, two receipts, a part payment, a
//! refused over-allocation, a refused reversal of an allocated invoice, an
//! allocation unit failed at its last step, an un-allocation that restores the open
//! items, and the aged lists at three dates, all through `l4.commands.dispatch`.
//! The golden file is worked by hand.

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::fixtures::FaultPoint;
use aurion_l1_ledger::posting::{
    CommitReceipt, DateRange, DocumentDates, DocumentType, PeriodSelector, TrialBalance,
};
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, ContactView, DocumentDraftInput, DraftLine, PriceMode,
    RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState, TaxCodeView,
};
use aurion_l2_subledger::ids::{AllocationId, ContactId, DraftId, TaxCodeId};
use aurion_l2_subledger::open_items::{
    AgedList, AllocationInput, AllocationReceipt, OpenItem, OpenItemQuery, OpenItemSide,
};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::{
    AgedListArgs, AllocateArgs, ListContactsArgs, ListOpenItemsArgs, ListTaxCodesArgs,
    PostDocumentArgs, ReverseDocumentArgs, SaveAccountArgs, SaveContactArgs, SaveDocumentDraftArgs,
    SaveTaxCodeArgs, TrialBalanceArgs, UnallocateArgs,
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

    fn at(&mut self, instant: &str) -> Result<(), String> {
        self.fresh.clock.set(utc(instant)?);
        Ok(())
    }

    fn account(&self, code: &str) -> Result<AccountId, String> {
        self.accounts
            .get(code)
            .copied()
            .ok_or_else(|| format!("account {code} was not saved"))
    }

    fn post(
        &mut self,
        args: &SaveDocumentDraftArgs,
        key_text: &str,
    ) -> Result<CommitReceipt, String> {
        let draft: DraftId = self.send(CommandName::SaveDocumentDraft, args)?;
        self.send(
            CommandName::PostDocument,
            &PostDocumentArgs {
                draft_id: draft,
                idempotency_key: key(key_text)?,
            },
        )
    }

    fn invoice(
        &mut self,
        who: ContactId,
        code: TaxCodeId,
        net: &str,
        due: Option<&str>,
        on: &str,
    ) -> Result<SaveDocumentDraftArgs, String> {
        let mut dates = DocumentDates::on(date(on)?);
        dates.due_date = due.map(date).transpose()?;
        Ok(SaveDocumentDraftArgs {
            draft: DraftDraft::input(
                DocumentType::SalesInvoice,
                Some(who),
                None,
                dates,
                self.account("4000")?,
                net,
                Some(code),
            ),
        })
    }

    fn settlement(
        &mut self,
        kind: DocumentType,
        who: ContactId,
        on: &str,
        amount: &str,
    ) -> Result<SaveDocumentDraftArgs, String> {
        let counter = self.account(if kind == DocumentType::CustomerReceipt {
            "1100"
        } else {
            "2000"
        })?;
        let bank = self.account("1000")?;
        Ok(SaveDocumentDraftArgs {
            draft: DraftDraft::input(
                kind,
                Some(who),
                Some(bank),
                DocumentDates::on(date(on)?),
                counter,
                amount,
                None,
            ),
        })
    }

    fn allocate(
        &mut self,
        from: &CommitReceipt,
        to: &CommitReceipt,
        amount: &str,
        on: &str,
        key_text: &str,
    ) -> Result<AllocateArgs, String> {
        let _ = &*self;
        Ok(AllocateArgs {
            allocation: AllocationInput {
                from_line: None,
                to_line: None,
                from: from.document_id,
                to: to.document_id,
                amount: money(amount),
                date: date(on)?,
            },
            idempotency_key: key(key_text)?,
        })
    }

    /// The open amount of a document as text; "0.00" when it is not an open item.
    fn open_of(&mut self, side: OpenItemSide, receipt: &CommitReceipt) -> Result<String, String> {
        let items: Vec<OpenItem> = self.send(
            CommandName::ListOpenItems,
            &ListOpenItemsArgs {
                query: OpenItemQuery {
                    side,
                    contact_id: None,
                    as_of: None,
                },
            },
        )?;
        Ok(items
            .iter()
            .find(|item| item.document_id == receipt.document_id)
            .map_or_else(|| "0.00".to_owned(), |item| item.open.text.clone()))
    }

    fn rows(&mut self) -> Result<i64, String> {
        let raw = self.fresh.raw()?;
        raw.query_row("SELECT COUNT(*) FROM l2_allocation", [], |row| row.get(0))
            .map_err(|error| format!("the allocation rows: {error}"))
    }

    fn step(
        &mut self,
        step: &str,
        result: &str,
        extra: Vec<(&str, Value)>,
    ) -> Result<Value, String> {
        let rows = self.rows()?;
        let mut shown = Map::new();
        shown.insert("step".to_owned(), json!(step));
        shown.insert("result".to_owned(), json!(result));
        for (name, value) in extra {
            shown.insert(name.to_owned(), value);
        }
        shown.insert("allocation_rows".to_owned(), json!(rows));
        Ok(Value::Object(shown))
    }

    fn aged(&mut self, side: OpenItemSide, as_of: &str) -> Result<Value, String> {
        let list: AgedList = self.send(
            CommandName::AgedList,
            &AgedListArgs {
                side,
                as_of: date(as_of)?,
                contact_id: None,
            },
        )?;
        Ok(json!({
            "as_of": as_of,
            "side": match side { OpenItemSide::Receivable => "receivable", OpenItemSide::Payable => "payable" },
            "labels": list.bucket_labels,
            "buckets": list.bucket_totals.iter().map(|b| b.text.clone()).collect::<Vec<_>>(),
            "total": list.total.text,
            "control": list.control_total.text,
        }))
    }
}

fn money(text: &str) -> MoneyText {
    MoneyText {
        text: text.to_owned(),
        currency: test_data::CURRENCY.to_owned(),
    }
}

/// Builds the draft input of the script's documents.
struct DraftDraft;

impl DraftDraft {
    fn input(
        kind: DocumentType,
        who: Option<ContactId>,
        bank: Option<AccountId>,
        dates: DocumentDates,
        account: AccountId,
        amount: &str,
        code: Option<TaxCodeId>,
    ) -> DocumentDraftInput {
        DocumentDraftInput {
            supplier_reference: None,
            draft_id: None,
            document_type: kind,
            contact_id: who,
            bank_account: bank,
            to_bank_account: None,
            dates,
            price_mode: PriceMode::Exclusive,
            narrative: String::new(),
            lines: vec![DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: account,
                description: String::new(),
                amount: money(amount),
                tax_code_id: code,
                quantity: None,
            }],
        }
    }
}

pub(super) fn s06_settle(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s06-settle"));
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
    run.at("2030-02-01T09:00:00Z")?;
    for name in ["Acme Ltd", "Birch Co", "Supplier One"] {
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
    for (name, rate) in [("T20", "0.20"), ("T5", "0.05")] {
        let tax_code = TaxCodeInput {
            cartridge_code: None,
            tax_code_id: None,
            name: name.to_owned(),
            rate: rate.to_owned(),
            output_account: tax,
            input_account: tax,
            recoverable_percent: "100".to_owned(),
            rounding_mode: RoundingModeName::HalfUp,
            rounding_level: RoundingLevel::Line,
            state: TaxCodeState::Active,
        };
        let _: MasterDataReceipt =
            run.send(CommandName::SaveTaxCode, &SaveTaxCodeArgs { tax_code })?;
    }
    let contacts: Vec<ContactView> = run.send(CommandName::ListContacts, &ListContactsArgs {})?;
    let codes: Vec<TaxCodeView> = run.send(CommandName::ListTaxCodes, &ListTaxCodesArgs {})?;
    let (acme, birch, supplier) = (
        contacts[0].contact_id,
        contacts[1].contact_id,
        contacts[2].contact_id,
    );
    let (t20, t5) = (codes[0].tax_code_id, codes[1].tax_code_id);
    let name_of = |id: ContactId| {
        contacts
            .iter()
            .find(|c| c.contact_id == id)
            .map_or_else(String::new, |c| c.name.clone())
    };

    // SI-1 (Acme, net 1000.00 at 20%, due 2030-03-01) and SI-2 (Birch, net 500.00 at 5%).
    let args = run.invoice(acme, t20, "1000.00", Some("2030-03-01"), "2030-02-01")?;
    let si1 = run.post(&args, "si-1")?;
    // A bill and a payment on the payables side.
    run.at("2030-02-03T09:00:00Z")?;
    let mut bill = run.invoice(supplier, t20, "400.00", None, "2030-02-03")?;
    bill.draft.document_type = DocumentType::PurchaseBill;
    bill.draft.lines[0].account_id = run.account("5000")?;
    let _pb1 = run.post(&bill, "pb-1")?;

    run.at("2030-02-10T09:00:00Z")?;
    let args = run.invoice(birch, t5, "500.00", None, "2030-02-10")?;
    let si2 = run.post(&args, "si-2")?;
    let _ = &si2;
    // Receipts.
    run.at("2030-02-15T09:00:00Z")?;
    let args = run.settlement(DocumentType::CustomerReceipt, acme, "2030-02-15", "1000.00")?;
    let cr1 = run.post(&args, "cr-1")?;
    run.at("2030-02-18T09:00:00Z")?;
    let args = run.settlement(DocumentType::CustomerReceipt, acme, "2030-02-18", "300.00")?;
    let cr2 = run.post(&args, "cr-2")?;
    run.at("2030-02-20T09:00:00Z")?;
    let args = run.settlement(
        DocumentType::SupplierPayment,
        supplier,
        "2030-02-20",
        "120.00",
    )?;
    let _sp1 = run.post(&args, "sp-1")?;
    actual.insert(
        "receipts".to_owned(),
        json!([
            {"step": "receipt 1", "journal_code": cr1.journal_code, "number": cr1.number},
            {"step": "receipt 2", "journal_code": cr2.journal_code, "number": cr2.number},
        ]),
    );

    let mut steps = Vec::new();
    // The part payment.
    run.at("2030-02-21T09:00:00Z")?;
    let args = run.allocate(&cr1, &si1, "1000.00", "2030-02-15", "alloc-1")?;
    let made: AllocationReceipt = run.send(CommandName::Allocate, &args)?;
    let (invoice, receipt) = (
        run.open_of(OpenItemSide::Receivable, &si1)?,
        run.open_of(OpenItemSide::Receivable, &cr1)?,
    );
    steps.push(run.step(
        "allocate receipt 1 to invoice 1 for 1000.00 (a part payment)",
        "ok",
        vec![
            ("invoice_1_open", json!(invoice)),
            ("receipt_1_open", json!(receipt)),
        ],
    )?);
    // The over-allocation is refused.
    let args = run.allocate(&cr2, &si1, "200.01", "2030-02-21", "alloc-2")?;
    let code = run.refused(CommandName::Allocate, &args)?;
    let invoice = run.open_of(OpenItemSide::Receivable, &si1)?;
    steps.push(run.step(
        "allocate receipt 2 to invoice 1 for 200.01",
        &code,
        vec![("invoice_1_open", json!(invoice))],
    )?);
    // The reversal of an allocated invoice is refused.
    let reversal = ReverseDocumentArgs {
        document_id: si1.document_id,
        date: None,
        idempotency_key: key("rev-1")?,
    };
    let code = run.refused(CommandName::ReverseDocument, &reversal)?;
    let invoice = run.open_of(OpenItemSide::Receivable, &si1)?;
    steps.push(run.step(
        "reverse invoice 1 while it has a live allocation",
        &code,
        vec![("invoice_1_open", json!(invoice))],
    )?);
    // An allocation unit failed at its last step leaves no row.
    {
        let (ledger, _) = run.fresh.session()?.parts();
        ledger.arm(FaultPoint::UnitFinal);
    }
    let args = run.allocate(&cr2, &si1, "200.00", "2030-02-21", "alloc-3")?;
    let code = run.refused(CommandName::Allocate, &args)?;
    let (invoice, receipt) = (
        run.open_of(OpenItemSide::Receivable, &si1)?,
        run.open_of(OpenItemSide::Receivable, &cr2)?,
    );
    steps.push(run.step(
        "allocate receipt 2 to invoice 1 for 200.00 with the unit failed at its last step",
        &code,
        vec![
            ("invoice_1_open", json!(invoice)),
            ("receipt_2_open", json!(receipt)),
        ],
    )?);
    // The un-allocation restores the open items.
    run.at("2030-02-25T09:00:00Z")?;
    let _: AllocationReceipt = run.send(
        CommandName::Unallocate,
        &UnallocateArgs {
            allocation_id: made.allocation_id,
            idempotency_key: key("unalloc-1")?,
        },
    )?;
    let (invoice, receipt) = (
        run.open_of(OpenItemSide::Receivable, &si1)?,
        run.open_of(OpenItemSide::Receivable, &cr1)?,
    );
    steps.push(run.step(
        "un-allocate the first allocation",
        "ok",
        vec![
            ("invoice_1_open", json!(invoice)),
            ("receipt_1_open", json!(receipt)),
        ],
    )?);
    // Allocated again, after the un-allocation.
    run.at("2030-03-05T09:00:00Z")?;
    let args = run.allocate(&cr1, &si1, "1000.00", "2030-03-05", "alloc-4")?;
    let _: AllocationReceipt = run.send(CommandName::Allocate, &args)?;
    let (invoice, receipt) = (
        run.open_of(OpenItemSide::Receivable, &si1)?,
        run.open_of(OpenItemSide::Receivable, &cr1)?,
    );
    steps.push(run.step(
        "allocate receipt 1 to invoice 1 for 1000.00 again",
        "ok",
        vec![
            ("invoice_1_open", json!(invoice)),
            ("receipt_1_open", json!(receipt)),
        ],
    )?);
    let _ = AllocationId::from_row(1);
    actual.insert("steps".to_owned(), Value::Array(steps));

    let items: Vec<OpenItem> = run.send(
        CommandName::ListOpenItems,
        &ListOpenItemsArgs {
            query: OpenItemQuery {
                side: OpenItemSide::Receivable,
                contact_id: None,
                as_of: None,
            },
        },
    )?;
    actual.insert(
        "open_items".to_owned(),
        Value::Array(
            items
                .iter()
                .map(|i| json!({"journal": i.journal_code, "number": i.number, "contact": name_of(i.contact_id), "open": i.open.text}))
                .collect(),
        ),
    );
    let mut aged = Vec::new();
    for as_of in ["2030-02-14", "2030-02-19", "2030-03-31"] {
        aged.push(run.aged(OpenItemSide::Receivable, as_of)?);
    }
    aged.push(run.aged(OpenItemSide::Payable, "2030-03-31")?);
    actual.insert("aged".to_owned(), Value::Array(aged));
    let selector = PeriodSelector::Range(DateRange {
        start: date("0001-01-01")?,
        end: date("9999-12-31")?,
    });
    let balance: TrialBalance =
        run.send(CommandName::TrialBalance, &TrialBalanceArgs { selector })?;
    actual.insert(
        "trial_balance_total".to_owned(),
        json!(balance.total.minor.to_string()),
    );
    Ok(())
}
