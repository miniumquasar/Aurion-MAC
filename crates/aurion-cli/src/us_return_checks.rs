//! The checks of S29 on the draft of Form 01-114: a US vault with the Texas pack at module
//! version 2, driven only through `l4.commands.dispatch`. Every expected value is worked by
//! hand from US-G18 and US-U18 in docs/research/US.md.

use aurion_cart_us_sales::tx;
use aurion_l1_ledger::audit::Reason;
use aurion_l1_ledger::period::{StatutoryPeriodState, StatutoryPeriodView};
use aurion_l1_ledger::posting::{DocumentId, DocumentType};
use aurion_l4_practice::commands::args::{ListStatutoryPeriodsArgs, TransitionStatutoryPeriodArgs};
use aurion_l4_practice::commands::{
    CalendarPeriodView, CommandName, InstallPackArgs, ReturnArgs, ReturnDraftView, StatutoryCalendarArgs,
};
use serde_json::{Value, json};

use crate::ae_checks::{ae_lab, checklist, item, posted};
use crate::de_doc_checks;
use crate::eu_checks::{eu_lab, eu_pack, install_and_pin};
use crate::fr_checks::fr_lab;
use crate::fr_doc_checks;
use crate::period_checks::Lab;
use crate::s11_checks::{bill, draft_of, module_two_lab, period_of, sale};
use crate::uk_checks::UkLab;
use crate::us_checks::{tx_pack, us_pack};
use crate::us_doc_checks::{AT_AUSTIN, BILL, CERTIFIED, SALE, Steps, TO_AUSTIN, credit, plain, settled_of};

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

/// The November 2026 return period.
fn november(lab: &mut UkLab) -> Result<StatutoryPeriodView, String> {
    let views: Vec<StatutoryPeriodView> = lab.lab.send(
        CommandName::ListStatutoryPeriods,
        &ListStatutoryPeriodsArgs {
            obligation: Some(tx::RETURN.to_owned()),
            containing: Some("2026-11-15".parse().map_err(|error| format!("a date: {error}"))?),
            state: None,
        },
    )?;
    views.into_iter().next().ok_or_else(|| "no Texas return period holds November".to_owned())
}

fn period_args(period: &StatutoryPeriodView) -> ReturnArgs {
    ReturnArgs { statutory_period_id: period.statutory_period_id.to_string() }
}

fn draft(lab: &mut UkLab, period: &StatutoryPeriodView) -> Result<ReturnDraftView, String> {
    lab.lab.send(CommandName::GetReturnDraft, &period_args(period))
}

fn post(lab: &mut UkLab, kind: DocumentType, date: &str, rows: &[crate::us_doc_checks::Row]) -> Result<DocumentId, String> {
    let args = plain(lab, kind, date, rows)?;
    Ok(posted(lab, &args, date)?.document_id)
}

/// US-G18: the month of one Austin outlet, November 2026.
fn month(lab: &mut UkLab) -> Result<(), String> {
    let first = post(lab, SALE, "2026-11-02", &[("4000", "250.00", "ustx.s.origin", AT_AUSTIN)])?;
    post(lab, SALE, "2026-11-03", &[("4000", "1000.00", "ustx.s.cert", CERTIFIED)])?;
    post(lab, SALE, "2026-11-04", &[("4000", "500.00", "ustx.s.origin", AT_AUSTIN), ("4000", "50.00", "ustx.s.delivery", &[])])?;
    let args = credit(lab, "2026-11-20", first)?;
    posted(lab, &args, "the credit note")?;
    post(lab, BILL, "2026-11-10", &[("5000", "1000.00", "ustx.p.use", TO_AUSTIN)])?;
    post(lab, BILL, "2026-11-10", &[("5000", "500.00", "ustx.p.charged", TO_AUSTIN)])?;
    Ok(())
}

fn rows(draft: &ReturnDraftView) -> Vec<String> {
    draft.boxes.iter().map(|entry| format!("{} {}", entry.box_id, entry.value)).collect()
}

/// `id count bases|taxes sum` of the boxes named.
fn drills(draft: &ReturnDraftView) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for (id, tax) in [("1", false), ("2", false), ("3", false), ("5/2227016", false), ("booked.state", true)] {
        let entry = draft.boxes.iter().find(|entry| entry.box_id == id).ok_or_else(|| format!("no box {id}"))?;
        let mut sum = 0_i64;
        for part in &entry.drill {
            let text = if tax { &part.tax } else { &part.base };
            sum += text.replace('.', "").parse::<i64>().map_err(|_| format!("{text} is not an amount"))?;
        }
        let kind = if tax { "taxes" } else { "bases" };
        out.push(format!("{id} {} {kind} {}.{:02}", entry.drill.len(), sum / 100, sum % 100));
    }
    Ok(out)
}

fn finalise(period: &StatutoryPeriodView, to: StatutoryPeriodState, reason: Option<&str>) -> TransitionStatutoryPeriodArgs {
    TransitionStatutoryPeriodArgs {
        statutory_period_id: period.statutory_period_id,
        to,
        reason: reason.and_then(|text| Reason::new(text).ok()),
    }
}

/// The steps of `s29-us-01114` (US-G18).
pub fn form_01_114() -> Result<Steps, String> {
    let mut lab = settled_of(2)?;
    lab.lab.engage()?;
    month(&mut lab)?;
    let period = november(&mut lab)?;
    let built = draft(&mut lab, &period)?;
    let mut steps: Steps = Vec::new();
    let mut add = |step: &str, result: Value| steps.push((step.to_owned(), result));
    add("US-G18 the draft of November 2026", json!(rows(&built)));
    add("what the items drill to", json!(drills(&built)?));
    add("not shown", json!(built.omitted));
    add("the draft says what it is", json!(built.notes.first()));
    add("notes", json!(built.notes.len()));
    let review = item(&checklist(&mut lab, "2026-11")?, "us.sales_return_difference", &[]);
    let amounts: Vec<&str> = review["evidence"]
        .as_array()
        .map(|rows| rows.iter().filter_map(|row| row.as_str()?.rsplit(' ').next()).collect())
        .unwrap_or_default();
    add("November checklist: booked tax against the return", json!({"status": review["status"], "amounts": amounts}));
    let calendar: Vec<CalendarPeriodView> =
        lab.lab.send(CommandName::StatutoryCalendar, &StatutoryCalendarArgs { date: "2026-11-30".to_owned() })?;
    let due: Vec<Option<String>> = calendar
        .into_iter()
        .filter(|entry| entry.obligation == tx::RETURN && matches!(entry.code.as_str(), "2026-11" | "2026-12"))
        .map(|entry| entry.due_date)
        .collect();
    add("the printed due days of November and December 2026", json!(due));
    add("November 2026 is prepared", json!(lab.lab.outcome(CommandName::PrepareReturn, &period_args(&period))));
    add("November 2026 is now", json!(format!("{:?}", november(&mut lab)?.state)));
    Ok(steps)
}

fn outcome(lab: &mut UkLab, args: &aurion_l4_practice::commands::args::SaveDocumentDraftArgs) -> Result<String, String> {
    Ok(lab.try_post(args)?.map_or_else(|code| code, |_| "posted".to_owned()))
}

fn box_value(lab: &mut UkLab, period: &StatutoryPeriodView, id: &str) -> Result<Option<String>, String> {
    Ok(draft(lab, period)?.boxes.into_iter().find(|entry| entry.box_id == id).map(|entry| entry.value))
}

/// The steps of `s29-us-late-document` (US-U18).
pub fn late_document() -> Result<Steps, String> {
    let mut lab = settled_of(2)?;
    lab.lab.engage()?;
    let original = post(&mut lab, SALE, "2026-11-02", &[("4000", "250.00", "ustx.s.origin", AT_AUSTIN)])?;
    let period = november(&mut lab)?;
    let mut steps: Steps = Vec::new();
    let mut add = |step: &str, result: Value| steps.push((step.to_owned(), result));
    add("November 2026 is prepared", json!(lab.lab.outcome(CommandName::PrepareReturn, &period_args(&period))));
    let done = finalise(&period, StatutoryPeriodState::Finalised, None);
    add("the Owner finalises November 2026", json!(lab.lab.outcome(CommandName::TransitionStatutoryPeriod, &done)));
    let before = lab.lab.digest()?;
    let late_sale = plain(&mut lab, SALE, "2026-11-20", &[("4000", "100.00", "ustx.s.origin", AT_AUSTIN)])?;
    add("a sale dated 2026-11-20", json!(outcome(&mut lab, &late_sale)?));
    let args = plain(&mut lab, SALE, "2026-11-20", &[("4000", "100.00", "ustx.s.cert", CERTIFIED)])?;
    add("a sale under a certificate dated 2026-11-20", json!(outcome(&mut lab, &args)?));
    let args = plain(&mut lab, BILL, "2026-11-20", &[("5000", "100.00", "ustx.p.use", TO_AUSTIN)])?;
    add("an own-use bill dated 2026-11-20", json!(outcome(&mut lab, &args)?));
    let args = credit(&mut lab, "2026-11-25", original)?;
    add("a credit note dated 2026-11-25 against the sale", json!(outcome(&mut lab, &args)?));
    add("the refusals changed nothing", json!(lab.lab.digest()? == before));
    let args = plain(&mut lab, BILL, "2026-11-20", &[("5000", "100.00", "us.p.at_cost", &[])])?;
    add("a bill with no tax computed dated 2026-11-20", json!(outcome(&mut lab, &args)?));
    let args = credit(&mut lab, "2026-12-02", original)?;
    add("a credit note dated 2026-12-02 against the sale", json!(outcome(&mut lab, &args)?));
    add("Item 2 of November 2026 is still", json!(box_value(&mut lab, &period, "2")?));
    let views: Vec<StatutoryPeriodView> = lab.lab.send(
        CommandName::ListStatutoryPeriods,
        &ListStatutoryPeriodsArgs { obligation: Some(tx::RETURN.to_owned()), containing: Some("2026-12-02".parse().map_err(|error| format!("a date: {error}"))?), state: None },
    )?;
    let december = views.into_iter().next().ok_or("no Texas return period holds December")?;
    add("Item 2 of December 2026 takes the credit", json!(box_value(&mut lab, &december, "2")?));
    let reopen = finalise(&period, StatutoryPeriodState::Open, Some("amended return: a sale was missed"));
    add("the Owner reopens November 2026 with a reason", json!(lab.lab.outcome(CommandName::TransitionStatutoryPeriod, &reopen)));
    add("a sale dated 2026-11-20 after the reopening", json!(outcome(&mut lab, &late_sale)?));
    Ok(steps)
}

/// Installs both US packs in another country's vault, then prepares a Texas month in a vault
/// of its own: the other ledger's digest does not move (INV-C06).
/// `[us install, us-sales-tx install, the digest is unchanged]`.
fn beside_us(lab: &mut Lab) -> Result<Value, String> {
    let folder = tempfile::tempdir().map_err(|error| format!("no pack folder: {error}"))?;
    let packs = [
        us_pack(1).write(folder.path(), "us.aurpack").0,
        tx_pack(1).field("module_version", json!(2)).write(folder.path(), "us-sales-tx.aurpack").0,
    ];
    let before = lab.digest()?;
    let [us, texas] = packs.map(|path| lab.outcome(CommandName::InstallPack, &InstallPackArgs { path: path.display().to_string() }));
    let mut texan = settled_of(2)?;
    texan.lab.engage()?;
    month(&mut texan)?;
    let period = november(&mut texan)?;
    let prepared = texan.lab.outcome(CommandName::PrepareReturn, &period_args(&period));
    ensure!(prepared == "ok", "the Texas month is not prepared: {prepared}");
    Ok(json!([us, texas, lab.digest()? == before]))
}

/// The vault with one journal of 100.00 posted.
fn with_a_journal((lab, keep): (Lab, Box<dyn std::any::Any>), now: &str) -> Result<UkLab, String> {
    let mut vault = UkLab::from_fresh(lab.fresh, keep, now)?;
    vault.lab.journal("2030-01-02", "5000", "4000", "100.00", false)?.map_err(|code| format!("a journal: {code}"))?;
    Ok(vault)
}

/// The steps of `s29-other-vaults-unmoved`.
pub fn other_vaults() -> Result<Steps, String> {
    const DAY: &str = "2030-01-02T09:00:00Z";
    const NOW: &str = "2026-05-15T09:00:00Z";
    let mut steps: Steps = Vec::new();
    let mut add = |vault: &str, result: Value| {
        steps.push((
            format!("{vault}: us and us-sales-tx are installed; after a Texas month the ledger and the draft are as before"),
            result,
        ));
    };

    let mut uk = module_two_lab()?;
    sale(&mut uk, "2030-02-01", "1000.00")?;
    bill(&mut uk, "2030-02-20", "100.00")?;
    let period = period_of(&mut uk, "2030-02-15")?;
    let draft = draft_of(&mut uk, &period)?;
    let result = beside_us(&mut uk.lab)?;
    ensure!(draft_of(&mut uk, &period)? == draft, "the UK draft moved");
    add("uk", result);

    let mut ae = with_a_journal(ae_lab(DAY)?, DAY)?;
    add("ae", beside_us(&mut ae.lab)?);

    let mut de = de_doc_checks::monthly(NOW)?;
    de_doc_checks::fixture_month(&mut de, &mut Vec::new())?;
    add("de", beside_us(&mut de.lab)?);

    let mut fr = fr_doc_checks::monthly(NOW)?;
    fr_doc_checks::fixture_month(&mut fr, &mut Vec::new())?;
    add("fr", beside_us(&mut fr.lab)?);

    let mut german = with_a_journal(eu_lab(DAY)?, DAY)?;
    add("de+eu", beside_us(&mut german.lab)?);

    let (mut french, keep) = fr_lab(DAY)?;
    let pinned = install_and_pin(&mut french, "fr", &eu_pack(1), 1)?;
    ensure!(pinned == ("ok".to_owned(), "ok".to_owned()), "the eu pack in a French vault: {pinned:?}");
    let mut french = with_a_journal((french, keep), DAY)?;
    add("fr+eu", beside_us(&mut french.lab)?);
    Ok(steps)
}
