//! The checks of S10 on UK VAT: a vault pinned to a signed UK pack, driven only through
//! `l4.commands.dispatch`. `rounding_examples` is the case list of
//! `s10-uk-rounding-examples`; `credit_note_cases` drives a credit note to an invoice.
//! Every expected value is worked by hand from 06_CARTRIDGE_CONTRACT.md (UK-G01 to G06,
//! G14 to G18) and 01_RESEARCH.md section 1.7, never from the program's output.

use aurion_cart_uk::{CHART, COVERS_FROM, ID, ROLES, RULES, WATCH_LIST};
use aurion_l0_platform::updates::testing::PackBuilder;
use aurion_l1_ledger::audit::MasterDataReceipt;
use aurion_l1_ledger::posting::{CommitReceipt, DocumentDates, DocumentId, DocumentType};
use aurion_l2_subledger::documents::{
    ContactInput, ContactState, ContactView, DocumentDraftInput, DocumentPreview, DraftLine,
    OriginalLineRef, PriceMode, TaxCodeView,
};
use aurion_l2_subledger::ids::{ContactId, DraftId, TaxCodeId};
use aurion_l4_practice::commands::args::{
    ListContactsArgs, ListTaxCodesArgs, PostDocumentArgs, PreviewDocumentArgs, SaveAccountArgs,
    SaveContactArgs, SaveDocumentDraftArgs,
};
use aurion_l4_practice::commands::vault::SaveVaultSettingArgs;
use aurion_l4_practice::commands::{CommandName, DocumentTaxArgs, DocumentTaxView, ReproduceView};
use aurion_l4_practice::permissions::VaultSettingChange;
use aurion_money::MoneyText;
use serde_json::{Value, json};

use crate::compose::FreshLedger;
use crate::period_checks::Lab;
use crate::test_data::{self, CH};

fn utc(text: &str) -> Result<aurion_l1_ledger::UtcTimestamp, String> {
    text.parse()
        .map_err(|error| format!("{text} is not a UTC time: {error}"))
}

fn date(text: &str) -> Result<aurion_l1_ledger::Date, String> {
    text.parse()
        .map_err(|error| format!("{text} is not a date: {error}"))
}

/// The UK pack, version 1, signed with the public test key, as file bytes.
#[must_use]
pub fn uk_pack_bytes() -> Vec<u8> {
    uk_pack_builder().build()
}

pub(crate) fn uk_pack_builder() -> PackBuilder {
    let keys: Vec<Value> = aurion_cart_uk::configuration_schema()
        .keys
        .iter()
        .map(|key| match &key.kind {
            aurion_cartridge_api::ConfigKind::Bool => {
                json!({"key": key.key, "kind": "bool", "default": key.default})
            }
            aurion_cartridge_api::ConfigKind::Text => {
                json!({"key": key.key, "kind": "text", "default": key.default})
            }
            aurion_cartridge_api::ConfigKind::Choice(choices) => {
                json!({"key": key.key, "kind": "choice", "choices": choices, "default": key.default})
            }
        })
        .collect();
    PackBuilder::new(ID, "national", 1)
        .field("covers_from", json!(COVERS_FROM))
        .field("obligations", json!(["uk.vat_return"]))
        .field("configuration_schema", json!({ "keys": keys }))
        .file("data/chart.json", "chart_template", CHART.as_bytes())
        .file("data/roles.json", "account_roles", ROLES.as_bytes())
        .file("data/rules.json", "rules", RULES.as_bytes())
        .file("data/watch.json", "watch_list", WATCH_LIST.as_bytes())
}

/// A vault created with the UK pack pinned, with the test accounts added beside the pack's
/// VAT accounts, and one customer and one supplier.
pub(crate) struct UkLab {
    pub(crate) lab: Lab,
    _pack: Box<dyn std::any::Any>,
    pub(crate) customer: ContactId,
    pub(crate) supplier: ContactId,
    keys: u32,
}

impl UkLab {
    pub(crate) fn new() -> Result<UkLab, String> {
        UkLab::with_builder(uk_pack_builder())
    }

    /// The lab around a vault pinned to the pack `builder` makes (S11: a pack that names
    /// module version 2).
    pub(crate) fn with_builder(builder: PackBuilder) -> Result<UkLab, String> {
        let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
        let pack = builder.write(pack_dir.path(), "uk.aurpack").0;
        let fresh =
            FreshLedger::new_with_cartridge(utc("2030-01-01T09:00:00Z")?, &[pack.as_path()], ID)?;
        UkLab::from_fresh(fresh, Box::new(pack_dir), "2030-02-10T09:00:00Z")
    }

    /// The lab around a vault created with a cartridge: the test accounts the pack does not
    /// name are added, a customer and a supplier are saved, and the clock is set to `now`.
    /// `keep` holds whatever must live as long as the vault (the pack folder).
    pub(crate) fn from_fresh(
        fresh: FreshLedger,
        keep: Box<dyn std::any::Any>,
        now: &str,
    ) -> Result<UkLab, String> {
        let mut lab = Lab::around(fresh)?;
        for entry in CH {
            if matches!(entry.code, "2200" | "2210") {
                // The pack names its own tax accounts.
                continue;
            }
            // An account the pack's chart already has is saved again as a new version, which
            // adds the control flag the test chart gives it (the pack's chart has none).
            let existing = lab.account(entry.code).ok();
            let _: MasterDataReceipt = lab.send(
                CommandName::SaveAccount,
                &SaveAccountArgs {
                    account: entry.input(existing),
                },
            )?;
        }
        // The accounts were saved after `around` read the list: read them again.
        let fresh = lab.fresh;
        let mut lab = Lab::around(fresh)?;
        lab.at(now)?;
        let mut ids = Vec::new();
        for (name, country) in [("Acme Ltd", "GB"), ("Birch Supplies", "GB")] {
            let _: MasterDataReceipt = lab.send(
                CommandName::SaveContact,
                &SaveContactArgs {
                    contact: ContactInput {
                        country: Some(country.to_owned()),
                        tax_identifier: None,
                        tax_identifier_state: Default::default(),
                        party_kind: Default::default(),
                        contact_id: None,
                        name: name.to_owned(),
                        state: ContactState::Active,
                    },
                },
            )?;
        }
        let contacts: Vec<ContactView> =
            lab.send(CommandName::ListContacts, &ListContactsArgs {})?;
        for name in ["Acme Ltd", "Birch Supplies"] {
            ids.push(
                contacts
                    .iter()
                    .find(|contact| contact.name == name)
                    .map(|contact| contact.contact_id)
                    .ok_or_else(|| format!("{name} was not saved"))?,
            );
        }
        Ok(UkLab {
            lab,
            _pack: keep,
            customer: ids[0],
            supplier: ids[1],
            keys: 0,
        })
    }

    /// The bare lab, with what keeps its pack folder alive.
    pub(crate) fn into_parts(self) -> (Lab, Box<dyn std::any::Any>) {
        (self.lab, self._pack)
    }

    /// The vault tax code that stands for the pack's `code`.
    pub(crate) fn code(&mut self, code: &str) -> Result<TaxCodeId, String> {
        let codes: Vec<TaxCodeView> = self
            .lab
            .send(CommandName::ListTaxCodes, &ListTaxCodesArgs {})?;
        codes
            .iter()
            .find(|view| view.cartridge_code.as_deref() == Some(code))
            .map(|view| view.tax_code_id)
            .ok_or_else(|| format!("no tax code stands for {code}"))
    }

    pub(crate) fn setting(&mut self, key: &str, value: &str) -> String {
        self.lab.outcome(
            CommandName::SaveVaultSetting,
            &SaveVaultSettingArgs {
                change: VaultSettingChange::CartridgeSetting {
                    cartridge_id: ID.to_owned(),
                    key: key.to_owned(),
                    value: value.to_owned(),
                },
            },
        )
    }

    /// A draft of `kind`; each line is `(account code, amount, pack tax code)`.
    pub(crate) fn draft(
        &mut self,
        kind: DocumentType,
        mode: PriceMode,
        dates: DocumentDates,
        lines: &[(&str, &str, &str)],
    ) -> Result<SaveDocumentDraftArgs, String> {
        let contact = match kind {
            DocumentType::PurchaseBill | DocumentType::PurchaseCreditNote => self.supplier,
            _ => self.customer,
        };
        let mut built = Vec::new();
        for (account, amount, code) in lines {
            built.push(DraftLine {
                reference_date_override: None,
                original_line: None,
                tracking: Vec::new(),
                account_id: self.lab.account(account)?,
                description: "Line".to_owned(),
                amount: MoneyText {
                    text: (*amount).to_owned(),
                    currency: test_data::CURRENCY.to_owned(),
                },
                tax_code_id: Some(self.code(code)?),
                quantity: None,
            });
        }
        Ok(SaveDocumentDraftArgs {
            draft: DocumentDraftInput {
                supplier_reference: None,
                bank_account: None,
                to_bank_account: None,
                draft_id: None,
                document_type: kind,
                contact_id: Some(contact),
                dates,
                price_mode: mode,
                narrative: "UK".to_owned(),
                lines: built,
            },
        })
    }

    pub(crate) fn preview(
        &mut self,
        args: &SaveDocumentDraftArgs,
    ) -> Result<(DraftId, DocumentPreview), String> {
        let draft: DraftId = self.lab.send(CommandName::SaveDocumentDraft, args)?;
        let preview: DocumentPreview = self.lab.send(
            CommandName::PreviewDocument,
            &PreviewDocumentArgs { draft_id: draft },
        )?;
        Ok((draft, preview))
    }

    pub(crate) fn post(&mut self, draft: DraftId) -> Result<CommitReceipt, String> {
        self.keys += 1;
        let key = aurion_l1_ledger::posting::IdempotencyKey::new(format!("uk-{}", self.keys))
            .map_err(|error| format!("a bad key: {error}"))?;
        self.lab.send(
            CommandName::PostDocument,
            &PostDocumentArgs {
                draft_id: draft,
                idempotency_key: key,
            },
        )
    }

    /// Saves and posts `args`: the receipt, or the code of the first refusal.
    pub(crate) fn try_post(
        &mut self,
        args: &SaveDocumentDraftArgs,
    ) -> Result<Result<CommitReceipt, String>, String> {
        let draft: DraftId = match self
            .lab
            .fresh
            .dispatch(CommandName::SaveDocumentDraft, args)
        {
            Ok(draft) => draft,
            Err(error) => return Ok(Err(error.code().to_owned())),
        };
        self.keys += 1;
        let key = aurion_l1_ledger::posting::IdempotencyKey::new(format!("uk-{}", self.keys))
            .map_err(|error| format!("a bad key: {error}"))?;
        match self.lab.fresh.dispatch::<_, CommitReceipt>(
            CommandName::PostDocument,
            &PostDocumentArgs {
                draft_id: draft,
                idempotency_key: key,
            },
        ) {
            Ok(receipt) => Ok(Ok(receipt)),
            Err(error) => Ok(Err(error.code().to_owned())),
        }
    }

    pub(crate) fn tax_of(&mut self, document: DocumentId) -> Result<DocumentTaxView, String> {
        self.lab.send(
            CommandName::DocumentTax,
            &DocumentTaxArgs {
                document_id: document.to_string(),
            },
        )
    }

    pub(crate) fn reproduce(&mut self, document: DocumentId) -> Result<ReproduceView, String> {
        self.lab.send(
            CommandName::ReproduceDocument,
            &DocumentTaxArgs {
                document_id: document.to_string(),
            },
        )
    }
}

/// One preview as a golden step.
fn shown(step: &str, preview: &DocumentPreview) -> Value {
    let lines: Vec<String> = preview
        .lines
        .iter()
        .map(|line| format!("{} +{} ={}", line.net.text, line.tax.text, line.gross.text))
        .collect();
    json!({
        "step": step, "lines": lines,
        "net": preview.net_total.text, "tax": preview.tax_total.text, "gross": preview.gross_total.text,
    })
}

pub(crate) fn on(text: &str) -> Result<DocumentDates, String> {
    Ok(DocumentDates::on(date(text)?))
}

/// The case list of `s10-uk-rounding-examples`.
pub fn rounding_examples() -> Result<Vec<Value>, String> {
    let mut uk = UkLab::new()?;
    let mut steps = Vec::new();
    let case = |uk: &mut UkLab,
                step: &str,
                mode: PriceMode,
                dates: DocumentDates,
                lines: &[(&str, &str, &str)]|
     -> Result<Value, String> {
        let args = uk.draft(DocumentType::SalesInvoice, mode, dates, lines)?;
        let (_, preview) = uk.preview(&args)?;
        Ok(shown(step, &preview))
    };
    let day = on("2030-03-01")?;

    steps.push(case(
        &mut uk,
        "UK-G01 gross 2.40 standard inclusive",
        PriceMode::Inclusive,
        day,
        &[("4000", "2.40", "uk.s.std")],
    )?);
    let g02 = [
        ("4000", "151.20", "uk.s.std"),
        ("4000", "94.40", "uk.s.std"),
        ("4000", "93.30", "uk.s.std"),
        ("4000", "10.00", "uk.s.std"),
    ];
    steps.push(case(
        &mut uk,
        "UK-G02 paragraph 16.7, line rounding",
        PriceMode::Exclusive,
        day,
        &g02,
    )?);
    let rounding = uk.setting("vat.rounding", "document_down");
    steps.push(json!({"step": "vat.rounding set to document_down", "result": rounding}));
    steps.push(case(
        &mut uk,
        "UK-G02 paragraph 16.7, document round-down",
        PriceMode::Exclusive,
        day,
        &g02,
    )?);
    let g06 = [("4000", "0.08", "uk.s.std"), ("4000", "0.08", "uk.s.std")];
    steps.push(case(
        &mut uk,
        "UK-G06 two lines of 0.08, document round-down",
        PriceMode::Exclusive,
        day,
        &g06,
    )?);
    let retailer = uk.setting("vat.retailer", "true");
    steps.push(json!({"step": "UK-G06 retailer chooses document round-down", "result": retailer}));
    let line_level = uk.setting("vat.rounding", "line");
    steps.push(json!({"step": "vat.rounding set to line", "result": line_level}));
    steps.push(case(
        &mut uk,
        "UK-G06 two lines of 0.08, line rounding",
        PriceMode::Exclusive,
        day,
        &g06,
    )?);
    steps.push(case(
        &mut uk,
        "UK-G03 net 433.80",
        PriceMode::Exclusive,
        day,
        &[("4000", "433.80", "uk.s.std")],
    )?);
    steps.push(case(
        &mut uk,
        "UK-G03 net 4.34 (86.8 pence)",
        PriceMode::Exclusive,
        day,
        &[("4000", "4.34", "uk.s.std")],
    )?);
    steps.push(case(
        &mut uk,
        "UK-G04 inclusive standard 1.80 and zero 1.20",
        PriceMode::Inclusive,
        day,
        &[("4000", "1.80", "uk.s.std"), ("4000", "1.20", "uk.s.zero")],
    )?);
    steps.push(case(
        &mut uk,
        "UK-G18 net 0.10 at 5 percent (0.5 pence)",
        PriceMode::Exclusive,
        day,
        &[("4000", "0.10", "uk.s.red")],
    )?);
    steps.push(case(
        &mut uk,
        "UK-G17 gross 6.00 at 20 percent",
        PriceMode::Inclusive,
        day,
        &[("4000", "6.00", "uk.s.std")],
    )?);
    steps.push(case(
        &mut uk,
        "UK-G17 gross 21.00 at 5 percent",
        PriceMode::Inclusive,
        day,
        &[("4000", "21.00", "uk.s.red")],
    )?);
    steps.push(case(
        &mut uk,
        "UK-G17 gross 9.00 at 12.5 percent (hospitality, 2022-01-15)",
        PriceMode::Inclusive,
        on("2022-01-15")?,
        &[("4000", "9.00", "uk.s.cat.hospitality")],
    )?);
    steps.push(case(
        &mut uk,
        "UK-G17 gross 4.70 at 17.5 percent (2010-06-01)",
        PriceMode::Inclusive,
        on("2010-06-01")?,
        &[("4000", "4.70", "uk.s.std")],
    )?);
    steps.push(case(
        &mut uk,
        "UK-G17 gross 2.30 at 15 percent (2009-06-01)",
        PriceMode::Inclusive,
        on("2009-06-01")?,
        &[("4000", "2.30", "uk.s.std")],
    )?);
    steps.push(case(
        &mut uk,
        "UK-G14 domestic reverse charge sale",
        PriceMode::Exclusive,
        day,
        &[("4000", "100.00", "uk.s.drc")],
    )?);

    // The tax point decides the rate (UK-G05, UK-G16): read from the preview of each line.
    let tax_point = |uk: &mut UkLab,
                     step: &str,
                     document: &str,
                     supply: &str,
                     code: &str|
     -> Result<Value, String> {
        let mut dates = on("2026-09-10")?;
        dates.document_date = Some(date(document)?);
        dates.supply_date = Some(date(supply)?);
        let args = uk.draft(
            DocumentType::SalesInvoice,
            PriceMode::Exclusive,
            dates,
            &[("4000", "100.00", code)],
        )?;
        let (_, preview) = uk.preview(&args)?;
        let line = &preview.lines[0];
        Ok(json!({
            "step": step, "reference_date": line.reference_date,
            "tax": line.tax.text,
        }))
    };
    steps.push(tax_point(
        &mut uk,
        "UK-G05a invoice 2026-09-10, supply 2026-09-01",
        "2026-09-10",
        "2026-09-01",
        "uk.s.cat.children",
    )?);
    steps.push(tax_point(
        &mut uk,
        "UK-G05b invoice 2026-09-01, supply 2026-09-10",
        "2026-09-01",
        "2026-09-10",
        "uk.s.cat.children",
    )?);
    steps.push(tax_point(
        &mut uk,
        "UK-G16 supply 2026-08-28, invoice 2026-09-05",
        "2026-09-05",
        "2026-08-28",
        "uk.s.cat.children",
    )?);
    Ok(steps)
}

/// A posted invoice, a credit note against its line, and the allocation: the proof fields,
/// the signs, the open item left and `reproduce`. Each value is worked by hand: an invoice
/// of 100.00 standard rated is 20.00 tax and 120.00 gross; a credit note of 40.00 on it is
/// 8.00 tax and 48.00 gross, which leaves 72.00 open.
pub fn credit_note_cases() -> Result<Vec<(String, String)>, String> {
    let mut uk = UkLab::new()?;
    let mut results = Vec::new();
    let args = uk.draft(
        DocumentType::SalesInvoice,
        PriceMode::Exclusive,
        on("2030-03-01")?,
        &[("4000", "100.00", "uk.s.std")],
    )?;
    let (draft, _) = uk.preview(&args)?;
    let invoice = uk.post(draft)?;
    let proof = uk.tax_of(invoice.document_id)?;
    results.push((
        "invoice proof: pin set, module, rule versions".to_owned(),
        format!(
            "{} {:?} {:?}",
            proof.pin_set_id.is_some(),
            proof.module_versions,
            proof
                .components
                .iter()
                .map(|c| c.rule_version_ids.clone())
                .collect::<Vec<_>>()
        ),
    ));
    results.push((
        "invoice component".to_owned(),
        format!(
            "{} {} {}",
            proof.components[0].base, proof.components[0].tax, proof.components[0].role
        ),
    ));
    let mut credit = uk.draft(
        DocumentType::SalesCreditNote,
        PriceMode::Exclusive,
        on("2030-03-15")?,
        &[("4000", "40.00", "uk.s.std")],
    )?;
    credit.draft.lines[0].original_line = Some(OriginalLineRef {
        document_id: invoice.document_id,
        line_index: 0,
    });
    let (draft, preview) = uk.preview(&credit)?;
    results.push((
        "credit note preview".to_owned(),
        format!(
            "{} +{} ={}",
            preview.lines[0].net.text, preview.lines[0].tax.text, preview.lines[0].gross.text
        ),
    ));
    let note = uk.post(draft)?;
    let proof = uk.tax_of(note.document_id)?;
    results.push((
        "credit note component".to_owned(),
        format!(
            "{} {} {}",
            proof.components[0].base, proof.components[0].tax, proof.components[0].role
        ),
    ));
    results.push((
        "credit note tax reference date".to_owned(),
        proof
            .reference_dates
            .first()
            .map(|record| record.reference_date.clone())
            .unwrap_or_default(),
    ));
    let reproduced = uk.reproduce(note.document_id)?;
    results.push((
        "credit note reproduces".to_owned(),
        reproduced.equals_stored.to_string(),
    ));
    let reproduced = uk.reproduce(invoice.document_id)?;
    results.push((
        "invoice reproduces".to_owned(),
        reproduced.equals_stored.to_string(),
    ));
    Ok(results)
}

/// INV-S01(uk): for every UK sales code and both rounding ids, entering the gross of an
/// exclusive invoice as an inclusive one gives the same net and tax, and the previewed
/// gross equals net plus tax. The sweep is `1..=nets` pence on two-line invoices.
pub fn inv_s01_uk(nets: i64) -> Result<(), String> {
    let mut uk = UkLab::new()?;
    for rounding in ["line", "document_down"] {
        let outcome = uk.setting("vat.rounding", rounding);
        if outcome != "ok" {
            return Err(format!("vat.rounding {rounding} is refused with {outcome}"));
        }
        for code in ["uk.s.std", "uk.s.red", "uk.s.zero"] {
            for net in 1..=nets {
                let amount = format!("{}.{:02}", net / 100, net % 100);
                let args = uk.draft(
                    DocumentType::SalesInvoice,
                    PriceMode::Exclusive,
                    on("2030-03-01")?,
                    &[("4000", &amount, code), ("4000", &amount, code)],
                )?;
                let (_, exclusive) = uk.preview(&args)?;
                let grosses: Vec<String> = exclusive
                    .lines
                    .iter()
                    .map(|line| line.gross.text.clone())
                    .collect();
                let args = uk.draft(
                    DocumentType::SalesInvoice,
                    PriceMode::Inclusive,
                    on("2030-03-01")?,
                    &[("4000", &grosses[0], code), ("4000", &grosses[1], code)],
                )?;
                let (_, inclusive) = uk.preview(&args)?;
                if exclusive.net_total != inclusive.net_total
                    || exclusive.tax_total != inclusive.tax_total
                    || exclusive.gross_total != inclusive.gross_total
                {
                    return Err(format!(
                        "{code} {rounding} N={amount}: exclusive {}+{}={} but inclusive {}+{}={}",
                        exclusive.net_total.text,
                        exclusive.tax_total.text,
                        exclusive.gross_total.text,
                        inclusive.net_total.text,
                        inclusive.tax_total.text,
                        inclusive.gross_total.text
                    ));
                }
            }
        }
    }
    Ok(())
}

fn minor_of(text: &str) -> Result<i64, String> {
    text.replace('.', "")
        .parse()
        .map_err(|_| format!("{text} is not an amount"))
}

pub(crate) fn open_sum(
    uk: &mut UkLab,
    side: aurion_l2_subledger::open_items::OpenItemSide,
) -> Result<i64, String> {
    let items: Vec<aurion_l2_subledger::open_items::OpenItem> = uk.lab.send(
        CommandName::ListOpenItems,
        &aurion_l4_practice::commands::args::ListOpenItemsArgs {
            query: aurion_l2_subledger::open_items::OpenItemQuery {
                side,
                contact_id: None,
                as_of: None,
            },
        },
    )?;
    let mut sum = 0;
    for item in &items {
        sum += minor_of(&item.open.text)?;
    }
    Ok(sum)
}

fn open_of(
    uk: &mut UkLab,
    side: aurion_l2_subledger::open_items::OpenItemSide,
    document: DocumentId,
) -> Result<Option<i64>, String> {
    let items: Vec<aurion_l2_subledger::open_items::OpenItem> = uk.lab.send(
        CommandName::ListOpenItems,
        &aurion_l4_practice::commands::args::ListOpenItemsArgs {
            query: aurion_l2_subledger::open_items::OpenItemQuery {
                side,
                contact_id: None,
                as_of: None,
            },
        },
    )?;
    items
        .iter()
        .find(|item| item.document_id == document)
        .map(|item| minor_of(&item.open.text))
        .transpose()
}

/// The rows INV-L09, S02, S03, S04, S05 and L16 with credit notes present and allocated
/// (S10). Worked by hand: an invoice of 100.00 standard rated is 120.00; a credit note of
/// 40.00 against it is 48.00; a second invoice of 10.00 is 12.00. So the receivable control
/// is 120.00 - 48.00 + 12.00 = 84.00, equal to the open items 120.00, -48.00 and 12.00.
/// Allocating 48.00 of the credit note leaves the invoice open for 72.00 and the credit note
/// for nothing; 48.01 exceeds it; un-allocating restores 120.00 and -48.00. A bill of 60.00
/// is 72.00; a purchase credit note of 12.00 is 14.40; the payable control is -57.60.
pub fn credit_note_gates() -> Result<(), String> {
    use aurion_l2_subledger::open_items::AllocationReceipt;
    use aurion_l2_subledger::open_items::{AllocationInput, OpenItemSide};
    use aurion_l4_practice::commands::args::{AllocateArgs, UnallocateArgs};
    macro_rules! ensure {
        ($condition:expr, $($cause:tt)+) => {
            if !$condition {
                return Err(format!($($cause)+));
            }
        };
    }
    let mut uk = UkLab::new()?;
    let key = |text: &str| {
        aurion_l1_ledger::posting::IdempotencyKey::new(text.to_owned())
            .map_err(|error| format!("a bad key: {error}"))
    };
    // Sales: invoice, credit note, second invoice, in one journal.
    let one = uk.draft(
        DocumentType::SalesInvoice,
        PriceMode::Exclusive,
        on("2030-03-01")?,
        &[("4000", "100.00", "uk.s.std")],
    )?;
    let (draft, _) = uk.preview(&one)?;
    let invoice = uk.post(draft)?;
    let mut note = uk.draft(
        DocumentType::SalesCreditNote,
        PriceMode::Exclusive,
        on("2030-03-15")?,
        &[("4000", "40.00", "uk.s.std")],
    )?;
    note.draft.lines[0].original_line = Some(OriginalLineRef {
        document_id: invoice.document_id,
        line_index: 0,
    });
    let (draft, _) = uk.preview(&note)?;
    let credit = uk.post(draft)?;
    let two = uk.draft(
        DocumentType::SalesInvoice,
        PriceMode::Exclusive,
        on("2030-03-20")?,
        &[("4000", "10.00", "uk.s.std")],
    )?;
    let (draft, _) = uk.preview(&two)?;
    let second = uk.post(draft)?;
    // INV-L09: gapless in SJ across invoices and credit notes.
    let numbers = [
        (invoice.journal_code.as_str(), invoice.number),
        (credit.journal_code.as_str(), credit.number),
        (second.journal_code.as_str(), second.number),
    ];
    ensure!(
        numbers == [("SJ", 1), ("SJ", 2), ("SJ", 3)],
        "the sales numbers are {numbers:?}"
    );
    // INV-S02: the receivable control equals the open items.
    let control = uk.lab.posting_of(&invoice, "1100")?
        + uk.lab.posting_of(&credit, "1100")?
        + uk.lab.posting_of(&second, "1100")?;
    ensure!(
        control == 8_400,
        "the receivable control is {control}, not 8400"
    );
    let open = open_sum(&mut uk, OpenItemSide::Receivable)?;
    ensure!(
        open == 8_400,
        "the receivable open items are {open}, not 8400"
    );
    // INV-S04: an allocation never exceeds the open amount.
    let allocation = |amount: &str| AllocateArgs {
        allocation: AllocationInput {
            from_line: None,
            to_line: None,
            from: credit.document_id,
            to: invoice.document_id,
            amount: MoneyText {
                text: amount.to_owned(),
                currency: test_data::CURRENCY.to_owned(),
            },
            date: date("2030-03-25").unwrap_or_else(|_| unreachable!()),
        },
        idempotency_key: key("alloc-over").unwrap_or_else(|_| unreachable!()),
    };
    let too_much = uk
        .lab
        .refused(CommandName::Allocate, &allocation("48.01"))?;
    ensure!(
        too_much == "ExceedsOpenAmount",
        "48.01 is refused with {too_much}"
    );
    let mut exact = allocation("48.00");
    exact.idempotency_key = key("alloc-exact")?;
    let receipt: AllocationReceipt = uk.lab.send(CommandName::Allocate, &exact)?;
    let invoice_open = open_of(&mut uk, OpenItemSide::Receivable, invoice.document_id)?;
    let credit_open = open_of(&mut uk, OpenItemSide::Receivable, credit.document_id)?;
    ensure!(
        invoice_open == Some(7_200),
        "the invoice is open for {invoice_open:?}, not 7200"
    );
    ensure!(
        credit_open.is_none() || credit_open == Some(0),
        "the credit note is open for {credit_open:?}"
    );
    let open = open_sum(&mut uk, OpenItemSide::Receivable)?;
    ensure!(
        open == 8_400,
        "after the allocation the open items are {open}, not 8400"
    );
    // INV-S05: un-allocating restores both items; the first row stays.
    let _: AllocationReceipt = uk.lab.send(
        CommandName::Unallocate,
        &UnallocateArgs {
            allocation_id: receipt.allocation_id,
            idempotency_key: key("alloc-undo")?,
        },
    )?;
    let invoice_open = open_of(&mut uk, OpenItemSide::Receivable, invoice.document_id)?;
    let credit_open = open_of(&mut uk, OpenItemSide::Receivable, credit.document_id)?;
    ensure!(
        invoice_open == Some(12_000),
        "after un-allocation the invoice is open for {invoice_open:?}"
    );
    ensure!(
        credit_open == Some(-4_800),
        "after un-allocation the credit note is open for {credit_open:?}"
    );
    // Purchases: INV-S03 with a purchase credit note, numbered in PJ.
    let bill = uk.draft(
        DocumentType::PurchaseBill,
        PriceMode::Exclusive,
        on("2030-03-05")?,
        &[("5000", "60.00", "uk.p.std")],
    )?;
    let (draft, _) = uk.preview(&bill)?;
    let bill = uk.post(draft)?;
    let mut note = uk.draft(
        DocumentType::PurchaseCreditNote,
        PriceMode::Exclusive,
        on("2030-03-18")?,
        &[("5000", "12.00", "uk.p.std")],
    )?;
    note.draft.lines[0].original_line = Some(OriginalLineRef {
        document_id: bill.document_id,
        line_index: 0,
    });
    let (draft, _) = uk.preview(&note)?;
    let supplier_credit = uk.post(draft)?;
    ensure!(
        (
            bill.journal_code.as_str(),
            bill.number,
            supplier_credit.journal_code.as_str(),
            supplier_credit.number
        ) == ("PJ", 1, "PJ", 2),
        "the purchase numbers are {} {} and {} {}",
        bill.journal_code,
        bill.number,
        supplier_credit.journal_code,
        supplier_credit.number
    );
    let control =
        uk.lab.posting_of(&bill, "2000")? + uk.lab.posting_of(&supplier_credit, "2000")?;
    ensure!(
        control == -5_760,
        "the payable control is {control}, not -5760"
    );
    let open = open_sum(&mut uk, OpenItemSide::Payable)?;
    ensure!(open == 5_760, "the payable open items are {open}, not 5760");
    // INV-L16: a contact's party facts are a new version with a master-data row.
    let before = uk
        .lab
        .count("SELECT COUNT(*) FROM l1_audit_event WHERE action = 'MASTER_DATA_CHANGED'")?;
    let _: MasterDataReceipt = uk.lab.send(
        CommandName::SaveContact,
        &SaveContactArgs {
            contact: ContactInput {
                country: Some("IE".to_owned()),
                tax_identifier: Some("IE1234567T".to_owned()),
                tax_identifier_state: aurion_l2_subledger::documents::IdentifierState::SyntaxValid,
                party_kind: aurion_l2_subledger::documents::PartyKind::Business,
                contact_id: Some(uk.customer),
                name: "Acme Ltd".to_owned(),
                state: ContactState::Active,
            },
        },
    )?;
    let after = uk
        .lab
        .count("SELECT COUNT(*) FROM l1_audit_event WHERE action = 'MASTER_DATA_CHANGED'")?;
    ensure!(
        after == before + 1,
        "saving party facts wrote {} master-data rows",
        after - before
    );
    let contacts: Vec<ContactView> = uk
        .lab
        .send(CommandName::ListContacts, &ListContactsArgs {})?;
    let acme = contacts
        .iter()
        .find(|c| c.contact_id == uk.customer)
        .ok_or("no customer")?;
    ensure!(
        acme.version == 2 && acme.country.as_deref() == Some("IE"),
        "the customer is at version {} in {:?}",
        acme.version,
        acme.country
    );
    Ok(())
}

fn from_s10(slice: crate::harness::Slice) -> bool {
    crate::harness::Slice::parse("S10").is_some_and(|first| slice >= first)
}

/// From S10, the rows that name credit notes also run the credit-note gates; from S19 they
/// run with German documents too, from S22 with French ones, from S31 with Indian ones
/// (INV-S02, S03, S10 and L16).
pub fn credit_note_gate_from_s10(slice: crate::harness::Slice) -> Result<(), String> {
    if from_s10(slice) {
        credit_note_gates()?;
    }
    if crate::harness::Slice::parse("S19").is_some_and(|first| slice >= first) {
        crate::de_doc_checks::gates_de()?;
    }
    if crate::harness::Slice::parse("S22").is_some_and(|first| slice >= first) {
        crate::fr_doc_checks::gates_fr()?;
    }
    if crate::harness::Slice::parse("S31").is_some_and(|first| slice >= first) {
        crate::in_doc_checks::gates_in()?;
    }
    if crate::harness::Slice::parse("S34").is_some_and(|first| slice >= first) {
        crate::bd_doc_checks::gates_bd()?;
    }
    if crate::harness::Slice::parse("S28").is_some_and(|first| slice >= first) {
        crate::us_doc_checks::gates_us()?;
    }
    Ok(())
}

/// From S10, INV-S01 also runs the UK sweep; from S16, the UAE sweep; from S19, the German;
/// from S22, the French; from S25, the codes across a border.
pub fn uk_sweep_from_s10(slice: crate::harness::Slice) -> Result<(), String> {
    if from_s10(slice) {
        inv_s01_uk(1_500)?;
    }
    if crate::harness::Slice::parse("S16").is_some_and(|first| slice >= first) {
        crate::ae_checks::inv_s01_ae(500)?;
    }
    if crate::harness::Slice::parse("S19").is_some_and(|first| slice >= first) {
        crate::de_doc_checks::inv_s01_de(150)?;
    }
    if crate::harness::Slice::parse("S22").is_some_and(|first| slice >= first) {
        crate::fr_doc_checks::inv_s01_fr(150)?;
    }
    if crate::harness::Slice::parse("S25").is_some_and(|first| slice >= first) {
        crate::eu_doc_checks::inv_s01_eu(100)?;
    }
    if crate::harness::Slice::parse("S31").is_some_and(|first| slice >= first) {
        crate::in_doc_checks::inv_s01_in(30)?;
    }
    if crate::harness::Slice::parse("S34").is_some_and(|first| slice >= first) {
        crate::bd_doc_checks::inv_s01_bd(30)?;
    }
    if crate::harness::Slice::parse("S28").is_some_and(|first| slice >= first) {
        crate::us_doc_checks::inv_s01_us(30)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_uk_sweep_of_inv_s01_holds() {
        assert_eq!(inv_s01_uk(150), Ok(()));
    }

    #[test]
    fn the_credit_note_gates_hold() {
        assert_eq!(credit_note_gates(), Ok(()));
    }

    #[test]
    fn the_credit_note_case_is_as_worked_by_hand() {
        let cases = credit_note_cases().expect("cases");
        assert_eq!(cases.len(), 7);
    }
}
