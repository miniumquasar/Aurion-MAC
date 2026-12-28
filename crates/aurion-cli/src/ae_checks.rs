//! The checks of S15 on the United Arab Emirates cartridge: a vault created with a signed
//! `ae` pack, driven only through `l4.commands.dispatch`. Every expected value is worked by
//! hand from 06_CARTRIDGE_CONTRACT.md (AE-G04, AE-G05 as corrected in docs/research/AE.md)
//! and the VAT law, never from the
//! program's output.

use aurion_cart_ae::{CHART, CHECKLIST, COVERS_FROM, ID, POLICY, ROLES, RULES, TRACKING, WATCH_LIST};
use aurion_l0_platform::updates::testing::PackBuilder;
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::vault::SaveVaultSettingArgs;
use aurion_l4_practice::commands::{ListRuleVersionsArgs, RuleInForceArgs, RuleVersionListView, RuleVersionSetView};
use aurion_l4_practice::permissions::VaultSettingChange;
use serde_json::{Value, json};

use crate::compose::FreshLedger;
use crate::period_checks::Lab;

/// The `ae` pack, version 1, signed with the public test key.
pub(crate) fn ae_pack_builder() -> PackBuilder {
    ae_pack(1, RULES)
}

/// A cartridge's configuration schema as its pack manifest carries it.
pub(crate) fn schema_json(schema: &aurion_cartridge_api::ConfigurationSchema) -> Value {
    let keys: Vec<Value> = schema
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
    json!({ "keys": keys })
}

/// The `ae` pack `version` carrying `rules`, signed with the public test key.
pub(crate) fn ae_pack(version: u64, rules: &str) -> PackBuilder {
    PackBuilder::new(ID, "national", version)
        .field("covers_from", json!(COVERS_FROM))
        .field("obligations", json!([aurion_cart_ae::VAT]))
        .field("configuration_schema", schema_json(&aurion_cart_ae::configuration_schema()))
        .file("data/chart.json", "chart_template", CHART.as_bytes())
        .file("data/roles.json", "account_roles", ROLES.as_bytes())
        .file("data/policy.json", "ledger_policy", POLICY.as_bytes())
        .file("data/tracking.json", "tracking_categories", TRACKING.as_bytes())
        .file("data/checklist.json", "checklist_rules", CHECKLIST.as_bytes())
        .file("data/rules.json", "rules", rules.as_bytes())
        .file("data/watch.json", "watch_list", WATCH_LIST.as_bytes())
}

/// A UAE vault: created with the `ae` pack pinned, the clock at `now`. `keep` holds the
/// pack folder, which must live as long as the vault.
pub(crate) fn ae_lab(now: &str) -> Result<(Lab, Box<dyn std::any::Any>), String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = ae_pack_builder().write(pack_dir.path(), "ae.aurpack").0;
    let start = "2030-01-01T09:00:00Z"
        .parse()
        .map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    let mut lab = Lab::around(fresh)?;
    lab.at(now)?;
    Ok((lab, Box::new(pack_dir)))
}

/// One rule looked up on one date: `(version, payload)` or the refusal code.
pub(crate) fn in_force(lab: &mut Lab, rule: &str, date: &str) -> Value {
    let args = RuleInForceArgs {
        rule_ids: vec![rule.to_owned()],
        date: date.to_owned(),
    };
    match lab.send::<_, RuleVersionSetView>(CommandName::RuleInForce, &args) {
        Ok(set) => {
            let version = &set.versions[0];
            let payload: Value = serde_json::from_str(&version.payload).unwrap_or(Value::Null);
            json!({"version": version.version, "valid_from": version.valid_from, "payload": payload})
        }
        Err(_) => json!(lab.outcome(CommandName::RuleInForce, &args)),
    }
}

/// The steps of `s15-ae-dated-rules`, as `(step, result)`.
pub fn dated_rules() -> Result<Vec<(String, Value)>, String> {
    let (mut lab, _keep) = ae_lab("2030-02-10T09:00:00Z")?;
    let mut steps = Vec::new();
    let list: RuleVersionListView = lab.send(
        CommandName::ListRuleVersions,
        &ListRuleVersionsArgs {
            rule_id: "ae.vat.rate.standard".to_owned(),
        },
    )?;
    let listed: Vec<Value> = list
        .versions
        .iter()
        .map(|version| json!({"version": version.version, "valid_from": version.valid_from, "source": version.source}))
        .collect();
    steps.push(("versions of ae.vat.rate.standard".to_owned(), Value::Array(listed)));
    // AE-G04.
    steps.push(("AE-G04 standard rate on 2017-12-31".to_owned(), in_force(&mut lab, "ae.vat.rate.standard", "2017-12-31")));
    steps.push(("AE-G04 standard rate on 2018-01-01".to_owned(), in_force(&mut lab, "ae.vat.rate.standard", "2018-01-01")));
    // AE-G05, corrected by the research session (docs/research/AE.md AE-U16(c)).
    for on in ["2026-03-31", "2026-04-01"] {
        steps.push((format!("AE-G05 ae.vat.vd.days on {on}"), in_force(&mut lab, "ae.vat.vd.days", on)));
    }
    // The cartridge settings, as the Owner.
    let setting = |key: &str, value: &str| SaveVaultSettingArgs {
        change: VaultSettingChange::CartridgeSetting {
            cartridge_id: ID.to_owned(),
            key: key.to_owned(),
            value: value.to_owned(),
        },
    };
    for (key, value) in [
        ("ae.mode", "free_zone"),
        ("ae.mode", "offshore"),
        ("ae.establishment_emirate", "sharjah"),
        ("ae.vat_first_period_end", "2030-03-31"),
        ("ae.vat_first_period_end", "2030-03-30"),
    ] {
        let result = lab.outcome(CommandName::SaveVaultSetting, &setting(key, value));
        steps.push((format!("Owner sets {key} = {value}"), json!(result)));
    }
    Ok(steps)
}

// ---------------------------------------------------------------------------------------
// S16: UAE VAT on the existing invoice and bill, driven through `l4.commands.dispatch`.
// Test vaults keep the test base currency; the UAE amounts are entered in it unchanged
// (both currencies have two minor units), so every figure is the outline's own.
// ---------------------------------------------------------------------------------------

use aurion_l1_ledger::chart::TrackingCategory;
use aurion_l1_ledger::posting::{DateRange, DocumentId, DocumentType, PeriodSelector, TrialBalance};
use aurion_l2_subledger::documents::{PriceMode, ReferenceDateOverrideInput};
use aurion_l2_subledger::ids::ReconciliationId;
use aurion_l2_subledger::matching::{ReconciliationInput, ReconciliationStatus};
use aurion_l4_practice::commands::args::{
    FinaliseReconciliationArgs, ListTrackingArgs, SaveDocumentDraftArgs, SaveReconciliationArgs,
    SaveTrackingArgs, TrialBalanceArgs,
};
use aurion_l4_practice::commands::{InstallPackArgs, PackRef, PinPackSetArgs};
use aurion_l5_review::close::Checklist;
use aurion_l5_review::proposal::Proposer;

use crate::uk_checks::{UkLab, on};

type Steps = Vec<(String, Value)>;

/// A UAE vault with the test accounts, a customer and a supplier, the clock at `now`.
fn ae_documents_lab(now: &str) -> Result<UkLab, String> {
    let pack_dir = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = ae_pack_builder().write(pack_dir.path(), "ae.aurpack").0;
    let start = "2030-01-01T09:00:00Z"
        .parse()
        .map_err(|error| format!("a start time: {error:?}"))?;
    let fresh = FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?;
    UkLab::from_fresh(fresh, Box::new(pack_dir), now)
}

pub(crate) fn uk_checks_date(text: &str) -> Result<aurion_l1_ledger::Date, String> {
    text.parse().map_err(|error| format!("{text} is not a date: {error}"))
}

pub(crate) fn ae_setting(lab: &mut UkLab, key: &str, value: &str) -> String {
    lab.lab.outcome(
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

/// The stored components of a document, one text per component:
/// `line role base tax rule-version-ids`.
pub(crate) fn components(lab: &mut UkLab, document: DocumentId) -> Result<Value, String> {
    let view = lab.tax_of(document)?;
    Ok(json!(view
        .components
        .iter()
        .map(|c| format!("{} {} {} {} {}", c.line_index, c.role, c.base, c.tax, c.rule_version_ids.join(",")))
        .collect::<Vec<String>>()))
}

/// Saves and posts `args`; a refusal is an error naming `what`.
pub(crate) fn posted(ae: &mut UkLab, args: &SaveDocumentDraftArgs, what: &str) -> Result<aurion_l1_ledger::posting::CommitReceipt, String> {
    ae.try_post(args)?.map_err(|code| format!("{what} was refused: {code}"))
}

/// The trial balance of a range: `code balance` per account in minor units, and the total.
pub(crate) fn trial_balance(ae: &mut UkLab, start: &str, end: &str) -> Result<Value, String> {
    let codes = ["1000", "1100", "1210", "1211", "2000", "2210", "2211", "2220", "4000", "5000", "7990"];
    trial_balance_of(ae, start, end, &codes)
}

/// The trial balance of a range, naming the accounts of `codes`.
pub(crate) fn trial_balance_of(ae: &mut UkLab, start: &str, end: &str, codes: &[&str]) -> Result<Value, String> {
    let balance: TrialBalance = ae.lab.send(
        CommandName::TrialBalance,
        &TrialBalanceArgs {
            selector: PeriodSelector::Range(DateRange {
                start: uk_checks_date(start)?,
                end: uk_checks_date(end)?,
            }),
        },
    )?;
    let rows: Vec<String> = balance
        .rows
        .iter()
        .map(|row| {
            let code = codes
                .iter()
                .find(|code| ae.lab.account(code).ok() == Some(row.account_id))
                .copied()
                .unwrap_or("?");
            format!("{code} {}", row.balance.minor)
        })
        .collect();
    Ok(json!({"rows": rows, "total": balance.total.minor.to_string()}))
}

pub(crate) fn checklist(ae: &mut UkLab, month: &str) -> Result<Checklist, String> {
    ae.lab.send(CommandName::BuildChecklist, &json!({"month": month}))
}

/// One checklist item as `{status, evidence}`, each evidence row `note amount`; `absent`
/// when the list has no such item. `names` replaces document labels in the notes.
pub(crate) fn item(list: &Checklist, id: &str, names: &[(String, &str)]) -> Value {
    let Some(found) = list.items.iter().find(|item| item.id == id) else {
        return json!("absent");
    };
    let evidence: Vec<String> = found
        .evidence
        .iter()
        .map(|row| {
            let mut note = row.note.clone();
            for (label, name) in names {
                note = note.replace(label.as_str(), name);
            }
            format!("{note} {}", row.amount_minor.map_or("-".to_owned(), |minor| minor.to_string()))
        })
        .collect();
    json!({"status": format!("{:?}", found.status), "evidence": evidence})
}

/// The id of the value `value` of the book's tracking category `category`.
pub(crate) fn tracking_value(ae: &mut UkLab, category: &str, value: &str) -> Result<aurion_l1_ledger::chart::TrackingValueId, String> {
    let categories: Vec<TrackingCategory> = ae.lab.send(CommandName::ListTracking, &ListTrackingArgs {})?;
    categories
        .iter()
        .find(|have| have.name == category)
        .and_then(|have| have.values.iter().find(|have| have.name == value))
        .map(|have| have.value_id)
        .ok_or_else(|| format!("the book has no {category} value {value}"))
}

/// The steps of `s16-ae-treatments`, as `(step, result)`.
pub fn treatments() -> Result<Steps, String> {
    let mut ae = ae_documents_lab("2030-04-20T09:00:00Z")?;
    let mut steps = Vec::new();
    let sale = |ae: &mut UkLab, mode: PriceMode, date: &str, lines: &[(&str, &str, &str)]| {
        ae.draft(DocumentType::SalesInvoice, mode, on(date)?, lines)
    };
    // No first VAT period end: no statutory period, so the commit is refused.
    let args = sale(&mut ae, PriceMode::Exclusive, "2030-02-10", &[("4000", "100.00", "ae.s.std")])?;
    let refused = ae.try_post(&args)?.err().unwrap_or_else(|| "posted".to_owned());
    steps.push(("a sale before the first VAT period end is set".to_owned(), json!(refused)));
    let set = ae_setting(&mut ae, "ae.vat_first_period_end", "2030-03-31");
    steps.push(("Owner sets ae.vat_first_period_end = 2030-03-31".to_owned(), json!(set)));
    // AE-G01, G07, G11: one invoice with every sales code.
    let args = sale(
        &mut ae,
        PriceMode::Exclusive,
        "2030-02-10",
        &[
            ("4000", "100.00", "ae.s.std"),
            ("4000", "10000.00", "ae.s.zero"),
            ("4000", "10000.00", "ae.s.ex"),
            ("4000", "50.00", "ae.s.oos"),
            ("4000", "1000.00", "ae.s.dz"),
        ],
    )?;
    let invoice = posted(&mut ae, &args, "the UAE invoice")?.document_id;
    steps.push(("AE-G01, G07, G11 invoice components".to_owned(), components(&mut ae, invoice)?));
    // Every component is traceable: the module and pin set that decided, and the source of
    // the rule version it names.
    let view = ae.tax_of(invoice)?;
    let list: RuleVersionListView = ae.lab.send(
        CommandName::ListRuleVersions,
        &ListRuleVersionsArgs {
            rule_id: "ae.vat.rate.standard".to_owned(),
        },
    )?;
    let source = list.versions.iter().find(|v| v.version == 1).map(|v| v.source.clone());
    steps.push((
        "the invoice names its module, its pin set and the source of standard-rate version 1".to_owned(),
        json!({"module_versions": view.module_versions, "pin_set_id": view.pin_set_id, "source": source}),
    ));
    // AE-G03, G09, G10: one bill with standard, blocked and imported-service lines.
    let bill = ae.draft(
        DocumentType::PurchaseBill,
        PriceMode::Exclusive,
        on("2030-02-15")?,
        &[
            ("5000", "10000.00", "ae.p.std"),
            ("5000", "80000.00", "ae.p.blk"),
            ("5000", "1000000.00", "ae.p.rcs"),
        ],
    )?;
    let bill = posted(&mut ae, &bill, "the UAE bill")?.document_id;
    steps.push(("AE-G03, G09, G10 bill components".to_owned(), components(&mut ae, bill)?));
    // The fixture month: the invoice and the bill are all of February 2030.
    steps.push(("February 2030 trial balance".to_owned(), trial_balance(&mut ae, "2030-02-01", "2030-02-28")?));
    // AE-G08: inclusive, exclusive and the half-fils tie, previewed.
    for (step, mode, amount) in [
        ("AE-G08 gross 105.00 inclusive", PriceMode::Inclusive, "105.00"),
        ("AE-G08 net 100.00 exclusive", PriceMode::Exclusive, "100.00"),
        ("AE-G08 net 0.10, the tie", PriceMode::Exclusive, "0.10"),
    ] {
        let args = sale(&mut ae, mode, "2030-02-10", &[("4000", amount, "ae.s.std")])?;
        let (_, preview) = ae.preview(&args)?;
        steps.push((step.to_owned(), json!(preview.tax_total.text)));
    }
    // AE-G18: supply 2030-04-03, invoice 2030-04-05; a receipt of 2030-03-28 fixed the date
    // of supply, so the human overrides the line's reference date with a reason.
    let mut dates = on("2030-04-05")?;
    dates.document_date = Some(uk_checks_date("2030-04-05")?);
    dates.supply_date = Some(uk_checks_date("2030-04-03")?);
    let mut args = ae.draft(DocumentType::SalesInvoice, PriceMode::Exclusive, dates, &[("4000", "100.00", "ae.s.std")])?;
    args.draft.lines[0].reference_date_override = Some(ReferenceDateOverrideInput {
        date: uk_checks_date("2030-03-28")?,
        reason: String::new(),
    });
    let before = ae.lab.digest()?;
    let unreasoned = ae.try_post(&args)?.err().unwrap_or_else(|| "posted".to_owned());
    let unchanged = ae.lab.digest()? == before;
    steps.push((
        "AE-G18 an override with no reason".to_owned(),
        json!({"refused": unreasoned, "ledger_unchanged": unchanged}),
    ));
    if let Some(over) = args.draft.lines[0].reference_date_override.as_mut() {
        over.reason = "advance received 2030-03-28 before supply and invoice (VAT Law Art.25)".to_owned();
    }
    let advance = posted(&mut ae, &args, "the overridden invoice")?.document_id;
    let view = ae.tax_of(advance)?;
    let shown: Vec<String> = view
        .reference_dates
        .iter()
        .map(|line| {
            format!(
                "{} computed {} reason {}",
                line.reference_date,
                line.computed_date.as_deref().unwrap_or("-"),
                line.override_reason.as_deref().unwrap_or("-")
            )
        })
        .collect();
    steps.push(("AE-G18 reference date overridden by a human".to_owned(), json!(shown)));
    for (step, document) in [("invoice", invoice), ("bill", bill)] {
        let equal = ae.reproduce(document)?.equals_stored;
        steps.push((format!("the {step} reproduces from its stored versions"), json!(equal)));
    }
    steps.extend(unpaid_bill()?);
    steps.extend(free_zone()?);
    steps.push((
        "INV-C12 a proposal carrying a value of each category".to_owned(),
        json!(proposal_values()?),
    ));
    Ok(steps)
}

/// AE-G10: a bill of net 10,000 received 2030-01-10 and due 2030-01-31. Paid on 2030-07-31
/// it is never flagged; still open after six months it is listed in the August checklist
/// with the input tax recovered on it, and nothing is posted.
fn unpaid_bill() -> Result<Steps, String> {
    let mut ae = ae_documents_lab("2030-02-01T09:00:00Z")?;
    let mut steps = Vec::new();
    let set = ae_setting(&mut ae, "ae.vat_first_period_end", "2030-03-31");
    if set != "ok" {
        return Err(format!("the first period end is refused: {set}"));
    }
    let mut dates = on("2030-01-10")?;
    dates.received_date = Some(uk_checks_date("2030-01-10")?);
    dates.due_date = Some(uk_checks_date("2030-01-31")?);
    let mut bills = Vec::new();
    for name in ["bill A", "bill B"] {
        let args = ae.draft(DocumentType::PurchaseBill, PriceMode::Exclusive, dates, &[("5000", "10000.00", "ae.p.std")])?;
        let receipt = posted(&mut ae, &args, name)?;
        bills.push((format!("{}-{}", receipt.journal_code, receipt.number), name, receipt.document_id));
    }
    steps.push(("AE-G10 bill A components".to_owned(), components(&mut ae, bills[0].2)?));
    // Case A: paid in full on the last day of the window.
    ae.lab.at("2030-08-02T09:00:00Z")?;
    let paid = crate::s11_checks::settlement(&mut ae, DocumentType::SupplierPayment, "2030-07-31", "10500.00")?;
    crate::s11_checks::allocate(&mut ae, paid, bills[0].2, "10500.00", "2030-07-31", "ae-g10-a")?;
    let names: Vec<(String, &str)> = bills.iter().map(|(label, name, _)| (label.clone(), *name)).collect();
    let july = checklist(&mut ae, "2030-07")?;
    steps.push(("AE-G10 July 2030 checklist, the window ends 2030-07-31".to_owned(), item(&july, "ae.unpaid_bill", &names)));
    // Case B: still open on 2030-08-01.
    ae.lab.at("2030-09-02T09:00:00Z")?;
    let before = ae.lab.digest()?;
    let august = checklist(&mut ae, "2030-08")?;
    steps.push(("AE-G10 August 2030 checklist".to_owned(), item(&august, "ae.unpaid_bill", &names)));
    steps.push(("AE-G10 the flag posts nothing".to_owned(), json!(ae.lab.digest()? == before)));
    Ok(steps)
}

/// The bank account reconciled to `month_end` at a nil balance, and a backup made: what a
/// month with no bank movement needs besides its documents to be clear.
fn reviewer_part(ae: &mut UkLab, month_end: &str) -> Result<(), String> {
    let status: ReconciliationStatus = ae.lab.send(
        CommandName::SaveReconciliation,
        &SaveReconciliationArgs {
            reconciliation: ReconciliationInput {
                reconciliation_id: None,
                bank_account: ae.lab.account("1000")?,
                statement_date: uk_checks_date(month_end)?,
                statement_balance: aurion_money::MoneyText {
                    text: "0.00".to_owned(),
                    currency: crate::test_data::CURRENCY.to_owned(),
                },
            },
        },
    )?;
    let reconciliation_id: ReconciliationId = status.reconciliation_id;
    let _: ReconciliationStatus = ae.lab.send(
        CommandName::FinaliseReconciliation,
        &FinaliseReconciliationArgs { reconciliation_id },
    )?;
    let backups = ae.lab.fresh.directory().join("backups");
    std::fs::create_dir_all(&backups).map_err(|error| error.to_string())?;
    let _: Value = ae.lab.send(CommandName::BackupVault, &json!({"target": backups.display().to_string()}))?;
    Ok(())
}

/// AE-G12: in `free_zone` mode every income line carries an `ae.qfzp_class` value. A month
/// whose income lines are all tagged closes; a month with one untagged line is refused.
/// The first VAT period ends 2030-04-30, so neither month ends a VAT period.
fn free_zone() -> Result<Steps, String> {
    let mut ae = ae_documents_lab("2030-03-02T09:00:00Z")?;
    let mut steps = Vec::new();
    for (key, value) in [("ae.vat_first_period_end", "2030-04-30"), ("ae.mode", "free_zone")] {
        let set = ae_setting(&mut ae, key, value);
        steps.push((format!("AE-G12 Owner sets {key} = {value}"), json!(set)));
    }
    // February: the five classes of the outline, each line tagged.
    let lines = [
        ("qi", "6800000.00"),
        ("excl", "200000.00"),
        ("nq", "300000.00"),
        ("pe", "10000000.00"),
        ("fz_property", "2500000.00"),
    ];
    let coded: Vec<(&str, &str, &str)> = lines.iter().map(|(_, amount)| ("4000", *amount, "ae.s.zero")).collect();
    let mut args = ae.draft(DocumentType::SalesInvoice, PriceMode::Exclusive, on("2030-02-10")?, &coded)?;
    for (line, (class, _)) in args.draft.lines.iter_mut().zip(lines) {
        line.tracking = vec![tracking_value(&mut ae, "ae.qfzp_class", class)?];
    }
    posted(&mut ae, &args, "the tagged invoice")?;
    reviewer_part(&mut ae, "2030-02-28")?;
    let february = checklist(&mut ae, "2030-02")?;
    steps.push(("AE-G12 February, every income line tagged".to_owned(), item(&february, "ae.qfzp_tag", &[])));
    steps.push(("AE-G12 February, what fails".to_owned(), json!(february.failing())));
    let closed = ae.lab.outcome(CommandName::CloseMonth, &json!({"month": "2030-02", "digest": february.digest}));
    steps.push(("AE-G12 close February".to_owned(), json!(closed)));
    // March: one income line of 1,000 with no class.
    ae.lab.at("2030-04-02T09:00:00Z")?;
    let args = ae.draft(DocumentType::SalesInvoice, PriceMode::Exclusive, on("2030-03-10")?, &[("4000", "1000.00", "ae.s.zero")])?;
    let untagged = posted(&mut ae, &args, "the untagged invoice")?;
    let names = [(format!("{}-{}", untagged.journal_code, untagged.number), "the untagged invoice")];
    reviewer_part(&mut ae, "2030-03-31")?;
    let march = checklist(&mut ae, "2030-03")?;
    steps.push(("AE-G12 March, one income line untagged".to_owned(), item(&march, "ae.qfzp_tag", &names)));
    steps.push(("AE-G12 March, what fails".to_owned(), json!(march.failing())));
    let refused = ae.lab.outcome(CommandName::CloseMonth, &json!({"month": "2030-03", "digest": march.digest}));
    steps.push(("AE-G12 close March".to_owned(), json!(refused)));
    // Outside free-zone mode the rule does not apply.
    let set = ae_setting(&mut ae, "ae.mode", "mainland");
    let mainland = checklist(&mut ae, "2030-03")?;
    steps.push((
        "AE-G12 March in mainland mode".to_owned(),
        json!({"set": set, "item": item(&mainland, "ae.qfzp_tag", &[])}),
    ));
    Ok(steps)
}

/// The "From S16" part of INV-C12 (D-195): in a UAE vault a proposal that carries a value of
/// a pack category that is not Analysis is `ForbiddenField` and writes nothing; a value of
/// the book's own category is carried. One text per category, in the order tried.
pub(crate) fn proposal_values() -> Result<Vec<String>, String> {
    let mut ae = ae_documents_lab("2030-03-05T09:00:00Z")?;
    let _: Value = ae.lab.send(
        CommandName::SaveTracking,
        &SaveTrackingArgs {
            tracking: aurion_l1_ledger::chart::TrackingInput::Category {
                category_id: None,
                name: "Project".to_owned(),
                active: true,
            },
        },
    )?;
    let categories: Vec<TrackingCategory> = ae.lab.send(CommandName::ListTracking, &ListTrackingArgs {})?;
    let project = categories
        .iter()
        .find(|have| have.name == "Project")
        .map(|have| have.category_id)
        .ok_or("the Project category was not saved")?;
    let _: Value = ae.lab.send(
        CommandName::SaveTracking,
        &SaveTrackingArgs {
            tracking: aurion_l1_ledger::chart::TrackingInput::Value {
                value_id: None,
                category_id: project,
                name: "Alpha".to_owned(),
                active: true,
            },
        },
    )?;
    let mut values = Vec::new();
    for (category, value) in [("ae.emirate", "dubai"), ("ae.qfzp_class", "qi"), ("Project", "Alpha")] {
        values.push((category, tracking_value(&mut ae, category, value)?));
    }
    let t0 = ae.code("ae.p.std")?;
    let (lab, _keep) = ae.into_parts();
    let mut world = crate::s36_checks::World { lab, t0 };
    let line = world.line("2030-03-05", "-10.00", "PAPER")?;
    let mut outcomes = Vec::new();
    for (category, value) in values {
        let mut payload = world.payload("6000", "x")?;
        payload.tracking = vec![value];
        let before = world.lab.digest()?;
        let outcome = match crate::s36_checks::propose(&mut world, Proposer::Rule, line, payload) {
            Ok(_) => "proposed".to_owned(),
            Err(refusal) if world.lab.digest()? == before => refusal,
            Err(refusal) => format!("{refusal}, and the ledger changed"),
        };
        outcomes.push(format!("{category}: {outcome}"));
    }
    Ok(outcomes)
}

/// The "From S16" part of INV-C12, as a check.
pub(crate) fn c12_ae() -> Result<(), String> {
    let outcomes = proposal_values()?;
    let expected = [
        "ae.emirate: proposes: ForbiddenField",
        "ae.qfzp_class: proposes: ForbiddenField",
        "Project: proposed",
    ];
    if outcomes == expected {
        Ok(())
    } else {
        Err(format!("the proposals ended {outcomes:?}"))
    }
}

/// INV-C07 for `ae`: a UAE vault holds exactly the accounts of the pack's chart, whichever
/// way the setup questions are answered.
pub(crate) fn c07_ae() -> Result<(), String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = ae_pack_builder().write(folder.path(), "ae.aurpack").0;
    let start = "2030-01-01T09:00:00Z"
        .parse()
        .map_err(|error| format!("a start time: {error:?}"))?;
    for unified in [false, true] {
        let fresh = if unified {
            FreshLedger::new_with_cartridge_unified_answers(start, &[pack.as_path()], ID)?
        } else {
            FreshLedger::new_with_cartridge(start, &[pack.as_path()], ID)?
        };
        let mut lab = Lab::around(fresh)?;
        let accounts: Vec<aurion_l1_ledger::chart::Account> = lab.send(
            CommandName::ListAccounts,
            &aurion_l4_practice::commands::args::ListAccountsArgs::default(),
        )?;
        let mut codes: Vec<String> = accounts.into_iter().map(|account| account.code).collect();
        codes.sort();
        // The five accounts of data/chart.json.
        if codes != ["1210", "1211", "2210", "2211", "7990"] {
            return Err(format!("the UAE chart (unified answers {unified}) is {codes:?}"));
        }
    }
    Ok(())
}

/// The steps of `s16-ae-recompute`, as `(step, result)`: documents posted under pack 1 keep
/// their amounts after the Owner pins a pack 2 whose standard rate differs from 2030-03-01
/// (test data, not law), and `reproduce` returns the stored amounts, not the new rate's.
pub fn recompute() -> Result<Steps, String> {
    let mut ae = ae_documents_lab("2030-03-20T09:00:00Z")?;
    let mut steps = Vec::new();
    let set = ae_setting(&mut ae, "ae.vat_first_period_end", "2030-03-31");
    steps.push(("Owner sets ae.vat_first_period_end = 2030-03-31".to_owned(), json!(set)));
    let invoice_lines = [("4000", "100.00", "ae.s.std"), ("4000", "10000.00", "ae.s.zero")];
    let args = ae.draft(DocumentType::SalesInvoice, PriceMode::Exclusive, on("2030-03-10")?, &invoice_lines)?;
    let invoice = posted(&mut ae, &args, "the invoice")?.document_id;
    steps.push(("pack 1: an invoice dated 2030-03-10".to_owned(), components(&mut ae, invoice)?));
    let args = ae.draft(
        DocumentType::PurchaseBill,
        PriceMode::Exclusive,
        on("2030-03-12")?,
        &[
            ("5000", "10000.00", "ae.p.std"),
            ("5000", "80000.00", "ae.p.blk"),
            ("5000", "1000000.00", "ae.p.rcs"),
        ],
    )?;
    let bill = posted(&mut ae, &args, "the bill")?.document_id;
    steps.push(("pack 1: a bill dated 2030-03-12".to_owned(), components(&mut ae, bill)?));
    let balance_before = trial_balance(&mut ae, "2030-03-01", "2030-03-31")?;
    // Pack 2: the same rules with a second standard-rate version from 2030-03-01.
    let first = r#"{"version": 1, "valid_from": "2018-01-01", "payload": {"rate": "0.05"}, "source": "[01 §3.7 #27 Art.3]"}"#;
    let second = r#"{"version": 2, "valid_from": "2030-03-01", "payload": {"rate": "0.10"}, "source": "TEST DATA, not law"}"#;
    let rules = RULES.replacen(first, &format!("{first},\n    {second}"), 1);
    if rules == RULES {
        return Err("the standard-rate version was not found in the pack's rules".to_owned());
    }
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let pack = ae_pack(2, &rules).write(folder.path(), "ae-2.aurpack").0;
    let installed = ae.lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: pack.display().to_string() });
    steps.push(("pack 2 is installed".to_owned(), json!(installed)));
    let pinned = ae.lab.outcome(
        CommandName::PinPackSet,
        &PinPackSetArgs {
            packs: vec![PackRef {
                cartridge_id: ID.to_owned(),
                pack_version: 2,
            }],
        },
    );
    steps.push(("the Owner pins pack 2".to_owned(), json!(pinned)));
    let same = trial_balance(&mut ae, "2030-03-01", "2030-03-31")? == balance_before;
    steps.push(("the March trial balance is the same after the upgrade (INV-C03)".to_owned(), json!(same)));
    for (step, document) in [("invoice", invoice), ("bill", bill)] {
        let again = ae.reproduce(document)?;
        let shown: Vec<String> = again
            .components
            .iter()
            .map(|c| format!("{} {} {} {} {}", c.line_index, c.role, c.base, c.tax, c.rule_version_ids.join(",")))
            .collect();
        steps.push((
            format!("after the upgrade the {step} reproduces"),
            json!({"equals_stored": again.equals_stored, "components": shown}),
        ));
    }
    let args = ae.draft(DocumentType::SalesInvoice, PriceMode::Exclusive, on("2030-03-10")?, &invoice_lines)?;
    let later = posted(&mut ae, &args, "the later invoice")?.document_id;
    steps.push(("pack 2: the same invoice entered again".to_owned(), components(&mut ae, later)?));
    let pins = [ae.tax_of(invoice)?.pin_set_id, ae.tax_of(later)?.pin_set_id];
    steps.push(("the pin set each invoice names".to_owned(), json!(pins)));
    Ok(steps)
}

/// INV-S01(ae): for every `ae` code, entering the gross of an exclusive document as an
/// inclusive one gives the same net, tax and gross. The sweep is `1..=nets` fils on
/// two-line documents: invoices for the sales codes, bills for the purchase codes. At 5% the
/// rounding of both modes repeats every 420 fils, so 500 covers a whole cycle.
pub fn inv_s01_ae(nets: i64) -> Result<(), String> {
    let mut ae = ae_documents_lab("2030-03-01T09:00:00Z")?;
    let set = ae_setting(&mut ae, "ae.vat_first_period_end", "2030-03-31");
    if set != "ok" {
        return Err(format!("the first period end is refused: {set}"));
    }
    for code in aurion_cart_ae::modules::v1::tax_codes() {
        let (kind, account) = if code.sales {
            (DocumentType::SalesInvoice, "4000")
        } else {
            (DocumentType::PurchaseBill, "5000")
        };
        let code = code.code.as_str();
        for net in 1..=nets {
            let amount = format!("{}.{:02}", net / 100, net % 100);
            let args = ae.draft(kind, PriceMode::Exclusive, on("2030-03-01")?, &[(account, &amount, code), (account, &amount, code)])?;
            let (_, exclusive) = ae.preview(&args)?;
            let grosses: Vec<String> = exclusive.lines.iter().map(|line| line.gross.text.clone()).collect();
            let args = ae.draft(kind, PriceMode::Inclusive, on("2030-03-01")?, &[(account, &grosses[0], code), (account, &grosses[1], code)])?;
            let (_, inclusive) = ae.preview(&args)?;
            if exclusive.net_total != inclusive.net_total
                || exclusive.tax_total != inclusive.tax_total
                || exclusive.gross_total != inclusive.gross_total
            {
                return Err(format!(
                    "{code} N={amount}: exclusive {}+{}={} but inclusive {}+{}={}",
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
    Ok(())
}

#[cfg(test)]
mod s16_tests {
    #[test]
    fn the_ae_sweep_of_inv_s01_holds() {
        assert_eq!(super::inv_s01_ae(60), Ok(()));
    }
}
