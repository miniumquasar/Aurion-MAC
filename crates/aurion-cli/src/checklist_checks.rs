//! G: the accountant's checklist page on a UK vault. The checks are computed from the book; a
//! decision is recorded only by a Reviewer or Owner, with a reason and evidence and through
//! `record_decision` alone; one with an engine setting changes that setting; one effective inside
//! a locked period needs the person's own password; posted documents keep their figures and are
//! counted.

use aurion_l4_practice::checklist::{AccountantChecklistView, DecisionReceipt, RecordDecisionArgs};
use aurion_l4_practice::commands::args::SetLockDateArgs;
use aurion_l4_practice::commands::vault::SaveVaultSettingArgs;
use aurion_l4_practice::commands::{AccountantChecklistArgs, CommandName};
use aurion_l4_practice::permissions::VaultSettingChange;
use serde_json::{Value, json};

use crate::period_checks::REVIEWER_PASS;
use crate::s11_checks::{module_two_lab, sale};
use crate::uk_checks::UkLab;

fn view(uk: &mut UkLab) -> Result<AccountantChecklistView, String> {
    uk.lab.send(CommandName::AccountantChecklist, &AccountantChecklistArgs {})
}

fn states(view: &AccountantChecklistView) -> Value {
    Value::Object(view.checks.iter().map(|check| (check.id.clone(), json!(check.state))).collect())
}

fn decide(key: &str, choice: &str, effective_from: &str, passphrase: Option<&str>) -> RecordDecisionArgs {
    RecordDecisionArgs {
        key: key.to_owned(),
        choice: choice.to_owned(),
        reason: "Agreed with the client at the planning meeting.".to_owned(),
        evidence: "Engagement letter, section 4.".to_owned(),
        effective_from: effective_from.to_owned(),
        passphrase: passphrase.map(str::to_owned),
    }
}

/// `accountant-checklist`.
pub fn accountant_checklist() -> Result<Value, String> {
    let mut uk = module_two_lab()?;
    uk.lab.add_users()?;
    sale(&mut uk, "2030-02-01", "100.00")?;
    uk.lab.at("2030-02-10T09:00:00Z")?;
    let before = view(&mut uk)?;

    uk.lab.switch("P")?;
    let preparer_reads = uk.lab.outcome(CommandName::AccountantChecklist, &AccountantChecklistArgs {});
    let preparer_decides = uk.lab.outcome(CommandName::RecordDecision, &decide("vat_rounding", "line", "2030-02-01", None));
    uk.lab.switch("O")?;
    let through_settings = uk.lab.outcome(
        CommandName::SaveVaultSetting,
        &SaveVaultSettingArgs {
            change: VaultSettingChange::Setting { key: "decision.vat_rounding".to_owned(), value: "{}".to_owned() },
        },
    );
    let lock_set = uk.lab.outcome(
        CommandName::SetLockDate,
        &SetLockDateArgs { date: "2030-01-31".parse().map_err(|_| "a date")?, reason: None, passphrase: None },
    );

    uk.lab.switch("R")?;
    let unknown_choice = uk.lab.outcome(CommandName::RecordDecision, &decide("vat_rounding", "banker", "2030-02-01", None));
    let mut no_reason = decide("vat_rounding", "document_down", "2030-02-01", None);
    no_reason.reason = " ".to_owned();
    let without_reason = uk.lab.outcome(CommandName::RecordDecision, &no_reason);
    let rounding: DecisionReceipt =
        uk.lab.send(CommandName::RecordDecision, &decide("vat_rounding", "document_down", "2030-02-01", None))?;
    let locked_without_password =
        uk.lab.outcome(CommandName::RecordDecision, &decide("box_conversion", "whole_pounds_toward_zero", "2030-01-01", None));
    let locked_wrong_password = uk.lab.outcome(
        CommandName::RecordDecision,
        &decide("box_conversion", "whole_pounds_toward_zero", "2030-01-01", Some("not-my-password")),
    );
    let locked_with_password: DecisionReceipt = uk.lab.send(
        CommandName::RecordDecision,
        &decide("box_conversion", "whole_pounds_toward_zero", "2030-01-01", Some(REVIEWER_PASS)),
    )?;
    for (key, choice) in [("cash_exit", "guided_release_at_period_end"), ("locked_period_allocations", "refuse")] {
        let _: DecisionReceipt = uk.lab.send(CommandName::RecordDecision, &decide(key, choice, "2030-02-01", None))?;
    }
    let after = view(&mut uk)?;

    Ok(json!({
        "script": "accountant-checklist",
        "note": "The accountant's checklist page (plan section 35, tranche G) on a UK vault, with synthetic data only.",
        "before": states(&before),
        "preparer_reads": preparer_reads,
        "preparer_decides": preparer_decides,
        "decision_through_plain_settings": through_settings,
        "lock_set": lock_set,
        "unknown_choice": unknown_choice,
        "without_reason": without_reason,
        "rounding": {
            "version": rounding.version,
            "engine_setting_written": rounding.engine_setting_written,
            "affected_posted_documents": rounding.affected_posted_documents,
        },
        "locked_without_password": locked_without_password,
        "locked_wrong_password": locked_wrong_password,
        "locked_with_password": locked_with_password.version,
        "lock_date": after.lock_date,
        "after": states(&after),
        "periods_detail": after.checks.iter().find(|check| check.id == "periods_finalised").map(|check| check.detail.clone()),
        "decisions": after.decisions.iter().map(|decision| json!([
            decision.key,
            decision.version,
            decision.current.as_ref().map(|record| record.choice.clone()),
            decision.decided_by,
            decision.engine_value,
        ])).collect::<Vec<_>>(),
    }))
}

#[cfg(test)]
mod tests {
    /// G: the accountant's checklist matches its golden file.
    #[test]
    fn the_accountant_checklist_matches_its_golden_file() {
        let differences = crate::script::run("accountant-checklist").expect("a script");
        assert!(differences.is_empty(), "{differences:?}");
    }
}
