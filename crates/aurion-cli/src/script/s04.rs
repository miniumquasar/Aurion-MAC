//! The scenario of `s04-sales`: two contacts, two manual tax codes, four sales
//! invoices (exclusive and inclusive, line and document level), a refused
//! invoice, a replayed key, a reversal and the open items, all through
//! `l4.commands.dispatch`. The golden file is worked by hand.

use std::collections::BTreeMap;

use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::chart::AccountId;
use aurion_l1_ledger::posting::{
    CommitReceipt, DateRange, DocumentDates, DocumentId, DocumentType, PeriodSelector, TrialBalance,
};
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, ContactView, DocumentDraftInput, DocumentPreview, DraftLine,
    PriceMode, RoundingLevel, RoundingModeName, TaxCodeInput, TaxCodeState, TaxCodeView,
};
use aurion_l2_subledger::ids::{ContactId, DraftId, TaxCodeId};
use aurion_l2_subledger::open_items::{OpenItem, OpenItemQuery, OpenItemSide};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::{
    ListContactsArgs, ListOpenItemsArgs, ListTaxCodesArgs, PostDocumentArgs, PreviewDocumentArgs,
    ReverseDocumentArgs, SaveAccountArgs, SaveContactArgs, SaveDocumentDraftArgs, SaveTaxCodeArgs,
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

    fn draft(
        &self,
        contact: Option<ContactId>,
        mode: PriceMode,
        due: Option<&str>,
        lines: &[(&str, &str, TaxCodeId)],
    ) -> Result<SaveDocumentDraftArgs, String> {
        let mut dates = DocumentDates::on(date("2030-02-01")?);
        dates.due_date = due.map(date).transpose()?;
        let lines = lines
            .iter()
            .map(|(text, amount, code)| {
                Ok(DraftLine {
                    reference_date_override: None,
                    original_line: None,
                    tracking: Vec::new(),
                    account_id: self.account("4000")?,
                    description: (*text).to_owned(),
                    amount: MoneyText {
                        text: (*amount).to_owned(),
                        currency: test_data::CURRENCY.to_owned(),
                    },
                    tax_code_id: Some(*code),
                    quantity: None,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        Ok(SaveDocumentDraftArgs {
            draft: DocumentDraftInput {
                supplier_reference: None,
                bank_account: None,
                to_bank_account: None,
                draft_id: None,
                document_type: DocumentType::SalesInvoice,
                contact_id: contact,
                dates,
                price_mode: mode,
                narrative: "Invoice".to_owned(),
                lines,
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

    fn post(&mut self, step: &str, draft: DraftId, key_text: &str) -> Result<Value, String> {
        let receipt: CommitReceipt = self.send(
            CommandName::PostDocument,
            &PostDocumentArgs {
                draft_id: draft,
                idempotency_key: key(key_text)?,
            },
        )?;
        Ok(
            json!({"step": step, "journal_code": receipt.journal_code, "number": receipt.number, "replayed": receipt.replayed}),
        )
    }
}

pub(super) fn s04_sales(actual: &mut Map<String, Value>) -> Result<(), String> {
    actual.insert("script".to_owned(), json!("s04-sales"));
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

    // Master data.
    for name in ["Acme Ltd", "Birch Co"] {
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
    let tax_input =
        |name: &str, rate: &str, level: RoundingLevel, output: AccountId| TaxCodeInput {
            cartridge_code: None,
            tax_code_id: None,
            name: name.to_owned(),
            rate: rate.to_owned(),
            output_account: output,
            input_account: output,
            recoverable_percent: "100".to_owned(),
            rounding_mode: RoundingModeName::HalfUp,
            rounding_level: level,
            state: TaxCodeState::Active,
        };
    let tax = run.account("2200")?;
    let _: MasterDataReceipt = run.send(
        CommandName::SaveTaxCode,
        &SaveTaxCodeArgs {
            tax_code: tax_input("T20", "0.20", RoundingLevel::Line, tax),
        },
    )?;
    let _: MasterDataReceipt = run.send(
        CommandName::SaveTaxCode,
        &SaveTaxCodeArgs {
            tax_code: tax_input("T5", "0.05", RoundingLevel::Document, tax),
        },
    )?;

    let mut refusals = Map::new();
    let sales = run.account("4000")?;
    refusals.insert(
        "tax_account_not_tax_control".to_owned(),
        json!(run.refused(
            CommandName::SaveTaxCode,
            &SaveTaxCodeArgs {
                tax_code: tax_input("T9", "0.09", RoundingLevel::Line, sales)
            }
        )?),
    );
    refusals.insert(
        "tax_code_name_taken".to_owned(),
        json!(run.refused(
            CommandName::SaveTaxCode,
            &SaveTaxCodeArgs {
                tax_code: tax_input("T5", "0.07", RoundingLevel::Line, tax)
            }
        )?),
    );

    let contacts: Vec<ContactView> = run.send(CommandName::ListContacts, &ListContactsArgs {})?;
    let codes: Vec<TaxCodeView> = run.send(CommandName::ListTaxCodes, &ListTaxCodesArgs {})?;
    let (acme, birch) = (contacts[0].contact_id, contacts[1].contact_id);
    let (t20, t5) = (codes[0].tax_code_id, codes[1].tax_code_id);
    let name_of = |id: ContactId| {
        contacts
            .iter()
            .find(|c| c.contact_id == id)
            .map_or_else(String::new, |c| c.name.clone())
    };
    actual.insert(
        "contacts".to_owned(),
        json!(contacts.iter().map(|c| c.name.clone()).collect::<Vec<_>>()),
    );
    actual.insert(
        "tax_codes".to_owned(),
        json!(
            codes
                .iter()
                .map(|c| format!(
                    "{} {} {} {}",
                    c.name,
                    c.rate,
                    mode_text(c.rounding_mode),
                    level_text(c.rounding_level)
                ))
                .collect::<Vec<_>>()
        ),
    );

    // Preview, then post, four invoices.
    let mut previews = Vec::new();
    let mut posts = Vec::new();
    let args = run.draft(
        Some(acme),
        PriceMode::Exclusive,
        Some("2030-03-01"),
        &[("Work", "33.33", t20), ("Parts", "10.10", t20)],
    )?;
    let (d1, shown) = run.preview("invoice 1: exclusive, 20% half-up at line level", &args)?;
    previews.push(shown);
    posts.push(run.post("invoice 1", d1, "sales-1")?);
    posts.push(run.post("invoice 1 again with its key", d1, "sales-1")?);

    let args = run.draft(
        Some(birch),
        PriceMode::Inclusive,
        None,
        &[("Work", "100.00", t20)],
    )?;
    let (d2, shown) = run.preview("invoice 2: inclusive, 20% half-up at line level", &args)?;
    previews.push(shown);
    posts.push(run.post("invoice 2", d2, "sales-2")?);

    let args = run.draft(
        Some(acme),
        PriceMode::Exclusive,
        None,
        &[("a", "0.10", t5), ("b", "0.10", t5), ("c", "0.10", t5)],
    )?;
    let (d3, shown) = run.preview("invoice 3: exclusive, 5% half-up at document level", &args)?;
    previews.push(shown);
    posts.push(run.post("invoice 3", d3, "sales-3")?);

    // A draft without a contact is refused and takes no number.
    let args = run.draft(None, PriceMode::Exclusive, None, &[("x", "10.00", t20)])?;
    let orphan: DraftId = run.send(CommandName::SaveDocumentDraft, &args)?;
    refusals.insert(
        "invoice_without_contact".to_owned(),
        json!(run.refused(
            CommandName::PostDocument,
            &PostDocumentArgs {
                draft_id: orphan,
                idempotency_key: key("sales-x")?
            }
        )?),
    );

    let args = run.draft(
        Some(birch),
        PriceMode::Inclusive,
        None,
        &[("Work", "12.34", t20)],
    )?;
    let (d4, shown) = run.preview("invoice 4: inclusive, 20% half-up at line level", &args)?;
    previews.push(shown);
    posts.push(run.post("invoice 4, after the refused invoice", d4, "sales-4")?);

    // Reverse invoice 2.
    refusals.insert(
        "reverse_unknown_document".to_owned(),
        json!(run.refused(
            CommandName::ReverseDocument,
            &ReverseDocumentArgs {
                document_id: doc_id("99")?,
                date: None,
                idempotency_key: key("rev-x")?
            },
        )?),
    );
    let second = first_document_of(&mut run, 2)?;
    let receipt: CommitReceipt = run.send(
        CommandName::ReverseDocument,
        &ReverseDocumentArgs {
            document_id: second,
            date: None,
            idempotency_key: key("rev-2")?,
        },
    )?;
    posts.push(json!({"step": "reversal of invoice 2", "journal_code": receipt.journal_code, "number": receipt.number, "replayed": receipt.replayed}));

    actual.insert("previews".to_owned(), Value::Array(previews));
    actual.insert("refusals".to_owned(), Value::Object(refusals));
    actual.insert("posts".to_owned(), Value::Array(posts));
    let documents: Vec<Value> = run.send(
        CommandName::ListDocuments,
        &aurion_l4_practice::commands::args::ListDocumentsArgs::default(),
    )?;
    actual.insert("documents_after".to_owned(), json!(documents.len()));

    // Open items against the AR control account.
    let items: Vec<OpenItem> = run.send(
        CommandName::ListOpenItems,
        &ListOpenItemsArgs {
            query: OpenItemQuery {
                as_of: None,
                side: OpenItemSide::Receivable,
                contact_id: None,
            },
        },
    )?;
    actual.insert(
        "open_items".to_owned(),
        Value::Array(
            items
                .iter()
                .map(|item| {
                    json!({
                        "number": item.number, "contact": name_of(item.contact_id),
                        "due": item.due_date.map_or_else(|| "none".to_owned(), |d| d.to_string()),
                        "original": item.original.text, "open": item.open.text,
                    })
                })
                .collect(),
        ),
    );
    let acme_items: Vec<OpenItem> = run.send(
        CommandName::ListOpenItems,
        &ListOpenItemsArgs {
            query: OpenItemQuery {
                as_of: None,
                side: OpenItemSide::Receivable,
                contact_id: Some(acme),
            },
        },
    )?;
    actual.insert(
        "open_items_of_acme".to_owned(),
        json!(acme_items.iter().map(|i| i.number).collect::<Vec<_>>()),
    );
    let owed: i64 = items.iter().map(|i| minor_of(&i.open.text)).sum();
    actual.insert("open_items_total_minor".to_owned(), json!(owed.to_string()));

    let selector = PeriodSelector::Range(DateRange {
        start: date("0001-01-01")?,
        end: date("9999-12-31")?,
    });
    let balance: TrialBalance =
        run.send(CommandName::TrialBalance, &TrialBalanceArgs { selector })?;
    let mut balances = Map::new();
    for row in &balance.rows {
        let code = run.code_of(row.account_id);
        if ["1100", "2200", "4000"].contains(&code.as_str()) {
            balances.insert(code, json!(row.balance.minor.to_string()));
        }
    }
    let ar = balance
        .rows
        .iter()
        .find(|row| run.code_of(row.account_id) == "1100")
        .map_or(0, |row| row.balance.minor);
    actual.insert("balances_minor".to_owned(), Value::Object(balances));
    actual.insert(
        "trial_balance_total".to_owned(),
        json!(balance.total.minor.to_string()),
    );
    actual.insert("ar_control_equals_open_items".to_owned(), json!(ar == owed));
    Ok(())
}

fn mode_text(mode: RoundingModeName) -> &'static str {
    match mode {
        RoundingModeName::HalfUp => "half_up",
        RoundingModeName::HalfEven => "half_even",
        RoundingModeName::Down => "down",
        RoundingModeName::Up => "up",
        RoundingModeName::Floor => "floor",
        RoundingModeName::Ceiling => "ceiling",
    }
}

fn level_text(level: RoundingLevel) -> &'static str {
    match level {
        RoundingLevel::Line => "line",
        RoundingLevel::Document => "document",
    }
}

fn doc_id(text: &str) -> Result<DocumentId, String> {
    text.parse()
        .map_err(|error| format!("{text} is not a document id: {error}"))
}

/// The document with this number in journal SJ.
fn first_document_of(run: &mut Run, number: i64) -> Result<DocumentId, String> {
    let documents: Vec<aurion_l1_ledger::posting::DocumentView> = run.send(
        CommandName::ListDocuments,
        &aurion_l4_practice::commands::args::ListDocumentsArgs::default(),
    )?;
    documents
        .into_iter()
        .find(|d| d.journal_code == "SJ" && d.number == number)
        .map(|d| d.document_id)
        .ok_or_else(|| format!("SJ-{number} was not posted"))
}

/// The minor units of display text with two decimals.
fn minor_of(text: &str) -> i64 {
    text.replace('.', "").parse().unwrap_or(0)
}
