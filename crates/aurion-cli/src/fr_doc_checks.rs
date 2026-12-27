//! The checks of S22 on French VAT on documents: a vault created with a signed `fr` pack,
//! driven only through `l4.commands.dispatch`. Every expected value is worked by hand from
//! 06_CARTRIDGE_CONTRACT.md (FR-G07 to FR-G12, FR-G15, FR-G16, as corrected in
//! docs/research/FR.md) in the golden files of the scripts, never from the program's output.
//! FR-G05 and FR-G06 are dated before the pack's first day and are checked in the
//! cartridge's own golden cases. Test vaults keep the test base currency; the French amounts
//! are entered in it unchanged (both currencies have two minor units).

use aurion_cart_fr::{ID, RULES};
use aurion_l1_ledger::posting::{DocumentId, DocumentType};
use aurion_l2_subledger::documents::PriceMode;
use aurion_l2_subledger::open_items::AllocationReceipt;
use aurion_l4_practice::commands::args::UnallocateArgs;
use aurion_l4_practice::commands::{
    CommandName, InstallPackArgs, ListRuleVersionsArgs, PackRef, PinPackSetArgs, RuleVersionListView,
};
use serde_json::{Value, json};

use crate::ae_checks::{components, trial_balance_of};
use crate::compose::FreshLedger;
use crate::de_checks::set_of;
use crate::de_doc_checks::{
    advance_override_of, contact_versions, credit_note, dated, gates_of, periods, post, reference_dates,
    refusal, rename_customer, reproduced, sweep_code, totals,
};
use crate::fr_checks::{fr_pack, fr_pack_with};
use crate::s11_checks::{allocate, released, settlement};
use crate::uk_checks::{UkLab, on};

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

type Steps = Vec<(String, Value)>;

/// The clock of the French cases: after every document of 2026 they enter. A posting defines
/// the return periods of the years around today only, so the clock stays near the documents.
/// The vault has no fiscal year, so the strict back-posting rule of the pack is not in play.
const NOW: &str = "2026-06-10T09:00:00Z";

/// The words of the human who overrides a reference date (INV-C12).
const ADVANCE: &str = "advance received 2026-03-27 before the delivery (CGI art. 269-2-a)";

/// The accounts a French trial balance names: the test accounts and the VAT accounts of
/// the pack's chart that S22 posts to.
const ACCOUNTS: [&str; 12] = [
    "1000", "1100", "2000", "4000", "44562", "44566", "445669", "44571", "445719", "445891", "445892", "5000",
];

/// A French vault created at `now` with the signed `fr` pack pinned, the test accounts, a
/// customer and a supplier.
fn fr_lab(now: &str) -> Result<UkLab, String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = fr_pack(1).write(pack_dir.path(), "fr.aurpack").0;
    let start = now.parse().map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    UkLab::from_fresh(fresh, Box::new(pack_dir), now)
}

fn set(fr: &mut UkLab, key: &str, value: &str) -> String {
    set_of(&mut fr.lab, ID, key, value)
}

/// A French vault whose CA3 is monthly: a document with tax needs a return period.
pub(crate) fn monthly(now: &str) -> Result<UkLab, String> {
    let mut fr = fr_lab(now)?;
    let answer = set(&mut fr, "fr.ca3_periodicity", "monthly");
    ensure!(answer == "ok", "the periodicity is refused: {answer}");
    Ok(fr)
}

fn balance(fr: &mut UkLab, start: &str, end: &str) -> Result<Value, String> {
    trial_balance_of(fr, start, end, &ACCOUNTS)
}

/// The French fixture month, March 2026, in the normal regime: an invoice at the four
/// rates and five bills. Each document is returned with the name its steps use.
pub(crate) fn fixture_month(fr: &mut UkLab, steps: &mut Steps) -> Result<Vec<(&'static str, DocumentId)>, String> {
    let mut documents = Vec::new();
    let bill = DocumentType::PurchaseBill;
    let lines = [
        ("4000", "1000.00", "fr.s.goods.20"),
        ("4000", "200.00", "fr.s.goods.10"),
        ("4000", "100.00", "fr.s.goods.5_5"),
        ("4000", "100.00", "fr.s.goods.2_1"),
    ];
    let sale = post(fr, DocumentType::SalesInvoice, on("2026-03-02")?, &lines, "the four-rate invoice")?;
    steps.push(("goods at the four rates: invoice components".to_owned(), components(fr, sale)?));
    documents.push(("four-rate invoice", sale));
    // FR-G07: a passenger vehicle, net 15,000.00: the tax is not deductible.
    let vehicle = [("5000", "15000.00", "fr.p.nd.20")];
    let march = on("2026-03-05")?;
    steps.push(("FR-G07 vehicle bill, what is owed to the supplier".to_owned(), totals(fr, bill, PriceMode::Exclusive, march, &vehicle)?));
    let one = post(fr, bill, march, &vehicle, "the vehicle bill")?;
    steps.push(("FR-G07 vehicle bill components".to_owned(), components(fr, one)?));
    documents.push(("FR-G07 vehicle bill", one));
    // FR-G11: diesel for that vehicle, net 1,000.00: 80% of the tax is deductible.
    let two = post(fr, bill, on("2026-03-09")?, &[("5000", "1000.00", "fr.p.diesel")], "the diesel bill")?;
    steps.push(("FR-G11 diesel bill components".to_owned(), components(fr, two)?));
    documents.push(("FR-G11 diesel bill", two));
    let three = post(fr, bill, on("2026-03-10")?, &[("5000", "2000.00", "fr.p.immo.20")], "the fixed-asset bill")?;
    steps.push(("a fixed asset of net 2,000.00: bill components".to_owned(), components(fr, three)?));
    documents.push(("fixed-asset bill", three));
    // FR-G12: goods of customs value 5,000.00, released by customs on 2026-03-12 and entered
    // on 2026-03-16: the tax is owed and deducted on the return, nothing more to the supplier.
    let customs = dated("2026-03-16", Some("2026-03-12"), None, None)?;
    let import = [("5000", "5000.00", "fr.p.rc.imp.20")];
    let owed = totals(fr, bill, PriceMode::Exclusive, customs, &import)?;
    let four = post(fr, bill, customs, &import, "the import")?;
    steps.push((
        "FR-G12 import".to_owned(),
        json!({"components": components(fr, four)?, "reference": reference_dates(fr, four)?, "owed": owed["gross"]}),
    ));
    documents.push(("FR-G12 import", four));
    let five = post(fr, bill, on("2026-03-17")?, &[("5000", "1000.00", "fr.p.rc.ne.20")], "the bill of a supplier abroad")?;
    steps.push(("a supplier not established in France, net 1,000.00: bill components".to_owned(), components(fr, five)?));
    documents.push(("bill of a supplier not established in France", five));
    Ok(documents)
}

/// The steps of `s22-fr-treatments`, as `(step, result)`.
pub fn treatments() -> Result<Steps, String> {
    let mut fr = fr_lab(NOW)?;
    let mut steps = Vec::new();
    let sale = DocumentType::SalesInvoice;
    // No periodicity: no return period, so the commit is refused.
    let refused = refusal(&mut fr, sale, PriceMode::Exclusive, on("2026-03-02")?, &[("4000", "100.00", "fr.s.goods.20")])?;
    steps.push(("a sale before the periodicity is set".to_owned(), refused));
    let answer = set(&mut fr, "fr.ca3_periodicity", "monthly");
    steps.push(("Owner sets fr.ca3_periodicity = monthly".to_owned(), json!(answer)));
    let documents = fixture_month(&mut fr, &mut steps)?;
    // Every component is traceable: the module and pin set that decided, and the source of
    // the rule version it names.
    let view = fr.tax_of(documents[0].1)?;
    let list: RuleVersionListView = fr.lab.send(
        CommandName::ListRuleVersions,
        &ListRuleVersionsArgs {
            rule_id: "fr.vat.rate.normal".to_owned(),
        },
    )?;
    let source = list.versions.iter().find(|v| v.version == 1).map(|v| v.source.clone());
    steps.push((
        "the four-rate invoice names its module, its pin set and the source of normal-rate version 1".to_owned(),
        json!({"module_versions": view.module_versions, "pin_set_id": view.pin_set_id, "source": source}),
    ));
    steps.push(("March 2026 trial balance".to_owned(), balance(&mut fr, "2026-03-01", "2026-03-31")?));
    for (name, document) in &documents {
        steps.push((format!("the {name} belongs to the return of"), periods(&mut fr, *document)?));
    }
    // FR-G08: goods delivered on 2026-03-30 and invoiced on 2026-04-02.
    let delivered = dated("2026-04-02", Some("2026-04-02"), Some("2026-03-30"), None)?;
    let late = post(&mut fr, sale, delivered, &[("4000", "100.00", "fr.s.goods.20")], "the invoice of a March delivery")?;
    steps.push((
        "FR-G08 goods delivered 2026-03-30, invoiced 2026-04-02".to_owned(),
        json!({"reference": reference_dates(&mut fr, late)?, "return": periods(&mut fr, late)?}),
    ));
    // Rounding: per rate on the document's total, half up to the cent.
    let march = on("2026-03-02")?;
    let thirds = [("4000", "0.33", "fr.s.goods.20"); 3];
    steps.push(("three lines of net 0.33 at 20%".to_owned(), totals(&mut fr, sale, PriceMode::Exclusive, march, &thirds)?));
    for (step, amount, code) in [
        ("net 5.00 at 2.1%", "5.00", "fr.s.goods.2_1"),
        ("net 0.05 at 10%", "0.05", "fr.s.goods.10"),
        ("net 0.25 at 10%", "0.25", "fr.s.goods.10"),
    ] {
        let shown = totals(&mut fr, sale, PriceMode::Exclusive, march, &[("4000", amount, code)])?;
        steps.push((step.to_owned(), shown["tax"].clone()));
    }
    steps.push((
        "a price of 1,200.00 that includes tax at 20%".to_owned(),
        totals(&mut fr, sale, PriceMode::Inclusive, march, &[("4000", "1200.00", "fr.s.goods.20")])?,
    ));
    steps.push((
        "the franchise code outside the franchise".to_owned(),
        refusal(&mut fr, sale, PriceMode::Exclusive, march, &[("4000", "100.00", "fr.s.fr")])?,
    ));
    for (name, document) in &documents {
        let equal = fr.reproduce(*document)?.equals_stored;
        steps.push((format!("the {name} reproduces from its stored versions"), json!(equal)));
    }
    steps.extend(advance_override_of(&mut fr, "fr.s.goods.20", ADVANCE)?);
    steps.extend(services()?);
    steps.extend(franchise()?);
    steps.extend(credit_notes()?);
    Ok(steps)
}

/// One allocation as a golden step: what its release moved and the return it belongs to.
fn release(fr: &mut UkLab, made: &AllocationReceipt) -> Result<Value, String> {
    let document = made.tax_release.as_ref().ok_or("no release was posted")?.document_id;
    Ok(json!({"released": released(fr, made)?, "return": periods(fr, document)?}))
}

/// FR-G09 and FR-G10: the tax of a service waits for the payment, on the sale and on the
/// purchase (INV-S11), unless the vault pays on debits; and the period of a bill that
/// arrives late.
fn services() -> Result<Steps, String> {
    let mut fr = monthly(NOW)?;
    let mut steps = Vec::new();
    let sale = DocumentType::SalesInvoice;
    let bill = DocumentType::PurchaseBill;
    // FR-G09: net 1,000.00 defers 200.00; 40% and then 60% of the gross of 1,200.00 release
    // 80.00 and 120.00, each in the month of its receipt.
    let service = [("4000", "1000.00", "fr.s.srv.20")];
    let invoice = post(&mut fr, sale, on("2026-03-03")?, &service, "the service invoice")?;
    steps.push(("FR-G09 service invoice components".to_owned(), components(&mut fr, invoice)?));
    steps.push(("FR-G09 March 2026 trial balance before any receipt".to_owned(), balance(&mut fr, "2026-03-01", "2026-03-31")?));
    let receipt = DocumentType::CustomerReceipt;
    let a = settlement(&mut fr, receipt, "2026-03-10", "480.00")?;
    let b = settlement(&mut fr, receipt, "2026-04-15", "720.00")?;
    let one = allocate(&mut fr, a, invoice, "480.00", "2026-03-10", "fr-g09-1")?;
    steps.push(("FR-G09 allocate 480.00 on 2026-03-10".to_owned(), release(&mut fr, &one)?));
    let two = allocate(&mut fr, b, invoice, "720.00", "2026-04-15", "fr-g09-2")?;
    steps.push(("FR-G09 allocate 720.00 on 2026-04-15".to_owned(), release(&mut fr, &two)?));
    steps.push(("FR-G09 trial balance to the end of April 2026".to_owned(), balance(&mut fr, "2026-03-01", "2026-04-30")?));
    // Un-allocating takes the release back.
    let idempotency_key = fr.lab.next_key("fr-g09-3")?;
    let undone: AllocationReceipt = fr.lab.send(
        CommandName::Unallocate,
        &UnallocateArgs {
            allocation_id: two.allocation_id,
            idempotency_key,
        },
    )?;
    steps.push(("FR-G09 un-allocate the 720.00".to_owned(), released(&mut fr, &undone)?));
    // FR-G10: the tax of a service bought is deductible when the bill is paid.
    let bought = post(&mut fr, bill, on("2026-03-05")?, &[("5000", "1000.00", "fr.p.srv.20")], "the service bill")?;
    steps.push(("FR-G10 service bill components".to_owned(), components(&mut fr, bought)?));
    let payment = settlement(&mut fr, DocumentType::SupplierPayment, "2026-04-20", "1200.00")?;
    let paid = allocate(&mut fr, payment, bought, "1200.00", "2026-04-20", "fr-g10-1")?;
    steps.push(("FR-G10 pay the 1,200.00 on 2026-04-20".to_owned(), release(&mut fr, &paid)?));
    // FR-G10: an invoice of 2026-03-20 held on 2026-04-02. Ordinary input tax waits for the
    // bill; tax the buyer owes stays in March; one bill holding both is refused.
    let late = dated("2026-04-02", Some("2026-03-20"), None, Some("2026-04-02"))?;
    let own = [("5000", "1000.00", "fr.p.std.20")];
    let owed = [("5000", "1000.00", "fr.p.rc.ne.20")];
    let three = post(&mut fr, bill, late, &own, "the late ordinary bill")?;
    steps.push(("FR-G10 issued 2026-03-20, held 2026-04-02: ordinary input tax".to_owned(), periods(&mut fr, three)?));
    let four = post(&mut fr, bill, late, &owed, "the late reverse-charge bill")?;
    steps.push(("issued 2026-03-20, held 2026-04-02: tax the buyer owes".to_owned(), periods(&mut fr, four)?));
    steps.push((
        "issued 2026-03-20, held 2026-04-02: both on one bill".to_owned(),
        refusal(&mut fr, bill, PriceMode::Exclusive, late, &[own[0], owed[0]])?,
    ));
    // The option for debits: the tax of a service is owed when the invoice is issued.
    let answer = set(&mut fr, "fr.debit_option", "true");
    steps.push(("Owner sets fr.debit_option = true".to_owned(), json!(answer)));
    let issued = dated("2026-05-06", Some("2026-05-06"), Some("2026-04-28"), None)?;
    let debit = post(&mut fr, sale, issued, &service, "the invoice on debits")?;
    steps.push((
        "FR-G09 on debits: service of 2026-04-28 invoiced 2026-05-06".to_owned(),
        json!({
            "components": components(&mut fr, debit)?,
            "reference": reference_dates(&mut fr, debit)?,
            "return": periods(&mut fr, debit)?,
        }),
    ));
    Ok(steps)
}

/// FR-G15: the franchise. Its sales carry no tax and no component, so they need no return
/// period; its purchases are not built and are refused; the taxed codes are refused.
fn franchise() -> Result<Steps, String> {
    let mut fr = fr_lab(NOW)?;
    let mut steps = Vec::new();
    let sale = DocumentType::SalesInvoice;
    let answer = set(&mut fr, "fr.regime", "franchise");
    steps.push(("Owner sets fr.regime = franchise".to_owned(), json!(answer)));
    let february = on("2026-02-10")?;
    steps.push((
        "a franchise business charging the normal rate".to_owned(),
        refusal(&mut fr, sale, PriceMode::Exclusive, february, &[("4000", "100.00", "fr.s.goods.20")])?,
    ));
    let exempt = [("4000", "500.00", "fr.s.fr")];
    let shown = totals(&mut fr, sale, PriceMode::Exclusive, february, &exempt)?;
    let sold = post(&mut fr, sale, february, &exempt, "the franchise sale")?;
    steps.push((
        "FR-G15 a franchise sale of 500.00".to_owned(),
        json!({"totals": shown, "components": components(&mut fr, sold)?, "return": periods(&mut fr, sold)?}),
    ));
    steps.push((
        "a purchase under the franchise".to_owned(),
        refusal(&mut fr, DocumentType::PurchaseBill, PriceMode::Exclusive, on("2026-02-12")?, &[("5000", "100.00", "fr.p.std.20")])?,
    ));
    // The pack holds the ceilings from 2025-01-01: an earlier franchise sale has no rule.
    steps.push((
        "a franchise sale dated 2024-12-31".to_owned(),
        refusal(&mut fr, sale, PriceMode::Exclusive, on("2024-12-31")?, &exempt)?,
    ));
    steps.push(("February 2026 trial balance".to_owned(), balance(&mut fr, "2026-02-01", "2026-02-28")?));
    Ok(steps)
}

/// Credit notes of net 100.00 dated 2026-05-05: the rate is the original operation's, the
/// return is May's; against an unpaid service invoice the note reduces the tax that waits.
fn credit_notes() -> Result<Steps, String> {
    let mut fr = monthly(NOW)?;
    let mut steps = Vec::new();
    let cases = [
        ("sales credit note of 2026-05-05", DocumentType::SalesInvoice, DocumentType::SalesCreditNote, "4000", "fr.s.goods.20"),
        ("purchase credit note of 2026-05-05", DocumentType::PurchaseBill, DocumentType::PurchaseCreditNote, "5000", "fr.p.std.20"),
        (
            "credit note of 2026-05-05 against an unpaid service invoice",
            DocumentType::SalesInvoice,
            DocumentType::SalesCreditNote,
            "4000",
            "fr.s.srv.20",
        ),
    ];
    for (step, original, kind, account, code) in cases {
        let first = post(&mut fr, original, on("2026-03-02")?, &[(account, "1000.00", code)], "the original")?;
        let note = credit_note(&mut fr, kind, account, code, first, "2026-05-05")?;
        steps.push((
            step.to_owned(),
            json!({"components": components(&mut fr, note)?, "return": periods(&mut fr, note)?}),
        ));
    }
    Ok(steps)
}

/// The steps of `s22-fr-recompute`, as `(step, result)`. An invoice of 2014-01-15 keeps the
/// rule version of its day and the customer's name of the time after the customer is
/// renamed (INV-C04, INV-L16); a credit note of 2027 against it takes that version, not the
/// one in force on its own day. Documents posted under pack 1 keep their amounts after the
/// Owner pins a pack 2 whose normal rate differs from 2027-01-05 (test data, not law).
pub fn recompute() -> Result<Steps, String> {
    let mut fr = monthly("2014-01-20T09:00:00Z")?;
    let mut steps = Vec::new();
    let sale = DocumentType::SalesInvoice;
    let old = post(&mut fr, sale, on("2014-01-15")?, &[("4000", "100.00", "fr.s.goods.20")], "the invoice of 2014")?;
    steps.push(("an invoice dated 2014-01-15".to_owned(), components(&mut fr, old)?));
    let rows = rename_customer(&mut fr, "Acme France SAS")?;
    steps.push((
        "the customer is renamed".to_owned(),
        json!({"master_data_rows": rows, "versions": contact_versions(&mut fr)?}),
    ));
    steps.push(("the invoice of 2014 reproduces".to_owned(), reproduced(&mut fr, old)?));
    fr.lab.at("2027-01-20T09:00:00Z")?;
    let note = credit_note(&mut fr, DocumentType::SalesCreditNote, "4000", "fr.s.goods.20", old, "2027-01-10")?;
    steps.push((
        "a credit note of 2027-01-10 against the invoice of 2014".to_owned(),
        json!({"components": components(&mut fr, note)?, "return": periods(&mut fr, note)?}),
    ));
    let invoice_lines = [("4000", "100.00", "fr.s.goods.20"), ("4000", "100.00", "fr.s.goods.10")];
    let invoice = post(&mut fr, sale, on("2027-01-11")?, &invoice_lines, "the invoice")?;
    steps.push(("pack 1: an invoice dated 2027-01-11".to_owned(), components(&mut fr, invoice)?));
    let bill_lines = [("5000", "4000.00", "fr.p.std.20"), ("5000", "1000.00", "fr.p.rc.ne.20")];
    let bill = post(&mut fr, DocumentType::PurchaseBill, on("2027-01-12")?, &bill_lines, "the bill")?;
    steps.push(("pack 1: a bill dated 2027-01-12".to_owned(), components(&mut fr, bill)?));
    let balance_before = balance(&mut fr, "2027-01-01", "2027-01-31")?;
    // Pack 2: the same rules with a third normal-rate version from 2027-01-05.
    let second = r#"{"version": 2, "valid_from": "2027-01-01", "payload": {"rate": "0.20"}, "source": "[research FR-U13] CIBS art. L213-150, L213-151 (taux normal, métropole), version in force from 2027-01-01; ordonnance n° 2025-1247 art. 49"}"#;
    let third = r#"{"version": 3, "valid_from": "2027-01-05", "payload": {"rate": "0.25"}, "source": "TEST DATA, not law"}"#;
    let rules = RULES.replacen(second, &format!("{second},\n    {third}"), 1);
    ensure!(rules != RULES, "the normal-rate version was not found in the pack's rules");
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = fr_pack_with(2, &rules).write(folder.path(), "fr-2.aurpack").0;
    let installed = fr.lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: pack.display().to_string() });
    steps.push(("pack 2 is installed".to_owned(), json!(installed)));
    let pinned = fr.lab.outcome(
        CommandName::PinPackSet,
        &PinPackSetArgs {
            packs: vec![PackRef {
                cartridge_id: ID.to_owned(),
                pack_version: 2,
            }],
        },
    );
    steps.push(("the Owner pins pack 2".to_owned(), json!(pinned)));
    let same = balance(&mut fr, "2027-01-01", "2027-01-31")? == balance_before;
    steps.push(("the January 2027 trial balance is the same after the upgrade (INV-C03)".to_owned(), json!(same)));
    for (step, document) in [("invoice of 2014", old), ("invoice", invoice), ("bill", bill)] {
        steps.push((format!("after the upgrade the {step} reproduces"), reproduced(&mut fr, document)?));
    }
    let later = post(&mut fr, sale, on("2027-01-11")?, &invoice_lines, "the later invoice")?;
    steps.push(("pack 2: the same invoice entered again".to_owned(), components(&mut fr, later)?));
    let pins = [fr.tax_of(invoice)?.pin_set_id, fr.tax_of(later)?.pin_set_id];
    steps.push(("the pin set each invoice names".to_owned(), json!(pins)));
    Ok(steps)
}

/// INV-C04 for `fr`: every document of the fixture month reproduces from the rule versions
/// it stored.
// shortcut: `reproduce` recomputes with the cartridge's default settings, so this covers the
// normal regime with services taxed on payment; a document entered on debits or under the
// franchise needs the settings of its day stored with it before it can be checked.
pub(crate) fn c04_fr() -> Result<(), String> {
    let mut fr = monthly(NOW)?;
    for (name, document) in fixture_month(&mut fr, &mut Vec::new())? {
        ensure!(fr.reproduce(document)?.equals_stored, "the {name} does not reproduce");
    }
    Ok(())
}

/// INV-C12 for `fr`: an override of the reference date needs a reason, and is stored with
/// the date the cartridge computed.
pub(crate) fn c12_fr() -> Result<(), String> {
    let mut fr = monthly(NOW)?;
    let steps = advance_override_of(&mut fr, "fr.s.goods.20", ADVANCE)?;
    let expected = [
        json!({"refused": "ReasonRequired", "ledger_unchanged": true}),
        json!([format!("2026-03-27 computed 2026-04-07 reason {ADVANCE}")]),
        json!(["2026-03"]),
    ];
    let results: Vec<&Value> = steps.iter().map(|(_, result)| result).collect();
    ensure!(results == expected.iter().collect::<Vec<_>>(), "the override ended {results:?}");
    Ok(())
}

/// INV-S02, S03, S10 and L16 with French documents. Worked by hand at 20%: an invoice of
/// 100.00 is 120.00, a credit note of 40.00 against it 48.00 and a second invoice of 10.00
/// is 12.00, so the receivable control is 84.00 and equals the open items. A bill of 60.00
/// is 72.00 and a purchase credit note of 12.00 is 14.40: the payable control is -57.60.
pub(crate) fn gates_fr() -> Result<(), String> {
    gates_of(&mut monthly(NOW)?, "fr.s.goods.20", "fr.p.std.20", 8_400, 5_760, "Acme France SAS")
}

/// INV-S01(fr): for every `fr` code, entering the gross of an exclusive document as an
/// inclusive one gives the same net, tax and gross. The sweep is `1..=nets` cents on
/// two-line documents. At 20% and 10% the rounding repeats every 100 cents of the
/// document's net and at 5.5% every 200, so 150 cents a line covers a whole cycle; at 2.1%
/// it repeats every 1,000, so those codes are swept ten-thirds as far (500 cents a line at
/// 150). The franchise code is swept under the franchise, where it is the only code.
pub fn inv_s01_fr(nets: i64) -> Result<(), String> {
    let mut fr = monthly(NOW)?;
    for exempt in [false, true] {
        if exempt {
            let answer = set(&mut fr, "fr.regime", "franchise");
            ensure!(answer == "ok", "the franchise is refused: {answer}");
        }
        for code in aurion_cart_fr::modules::v1::tax_codes() {
            if exempt != (code.code == "fr.s.fr") {
                continue;
            }
            let far = if code.code.ends_with(".2_1") { nets * 10 / 3 } else { nets };
            sweep_code(&mut fr, code.sales, &code.code, "2026-03-02", far)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_fr_sweep_of_inv_s01_holds() {
        assert_eq!(super::inv_s01_fr(15), Ok(()));
    }

    #[test]
    fn the_gates_hold_with_french_documents() {
        assert_eq!(super::gates_fr(), Ok(()));
    }

    #[test]
    fn french_documents_reproduce_and_overrides_need_a_reason() {
        assert_eq!(super::c04_fr(), Ok(()));
        assert_eq!(super::c12_fr(), Ok(()));
    }
}
