//! E1 (AC27): practice acceptance. Return work on a UK vault is attempted with no engagement, an
//! engagement that does not permit it, an unresolved conflict and a resolved one; under the
//! two-person policy the preparer may not finalise, the named reviewer may, and a small team
//! stays blocked until the engagement records an approved alternative.

use aurion_l1_ledger::period::StatutoryPeriodState;
use aurion_l4_practice::commands::args::TransitionStatutoryPeriodArgs;
use aurion_l4_practice::commands::{CommandName, ReturnArgs};
use serde_json::{Value, json};

use crate::period_checks::engagement_setting;
use crate::s11_checks::{module_two_lab, period_of, sale};
use crate::uk_checks::UkLab;

fn engage(uk: &mut UkLab, value: &Value) -> String {
    uk.lab.outcome(CommandName::SaveVaultSetting, &engagement_setting(&value.to_string()))
}

/// `practice-acceptance`.
pub fn practice_acceptance() -> Result<Value, String> {
    let mut uk = module_two_lab()?;
    uk.lab.add_users()?;
    sale(&mut uk, "2030-02-01", "1000.00")?;
    let first = period_of(&mut uk, "2030-02-15")?.statutory_period_id;
    let second = period_of(&mut uk, "2030-05-15")?.statutory_period_id;
    let prepare = |id| ReturnArgs { statutory_period_id: format!("{id}") };
    let finalise = |id| TransitionStatutoryPeriodArgs {
        statutory_period_id: id,
        to: StatutoryPeriodState::Finalised,
        reason: None,
    };
    let base = json!({
        "client_authority": "Jo Client, director, engagement letter of 2030-01-05",
        "permitted_work": ["bookkeeping", "tax_returns"],
        "conflict": "none",
        "two_person": true,
        "reviewer": "Rita Reviewer",
    });
    let with = |changes: Value| {
        let mut value = base.clone();
        if let (Some(target), Some(source)) = (value.as_object_mut(), changes.as_object()) {
            target.extend(source.clone());
        }
        value
    };
    let saved = |answer: String| if answer == "ok" { Ok(()) } else { Err(format!("an engagement was not saved: {answer}")) };

    let without_engagement = uk.lab.outcome(CommandName::PrepareReturn, &prepare(first));
    let mut no_reviewer = base.clone();
    no_reviewer.as_object_mut().ok_or("an object")?.remove("reviewer");
    let two_person_without_reviewer = engage(&mut uk, &no_reviewer);
    saved(engage(&mut uk, &with(json!({"permitted_work": ["bookkeeping"]}))))?;
    let outside_permitted_work = uk.lab.outcome(CommandName::PrepareReturn, &prepare(first));
    saved(engage(&mut uk, &with(json!({"conflict": "unresolved"}))))?;
    let unresolved_conflict = uk.lab.outcome(CommandName::PrepareReturn, &prepare(first));
    saved(engage(&mut uk, &with(json!({
        "conflict": "resolved",
        "conflict_disposition": "The client's former partner is not a client of the practice; checked by the Owner on 2030-01-06.",
    }))))?;
    let resolved_conflict = uk.lab.outcome(CommandName::PrepareReturn, &prepare(first));
    let finalise_by_preparer = uk.lab.outcome(CommandName::TransitionStatutoryPeriod, &finalise(first));
    uk.lab.switch("R")?;
    let finalise_by_named_reviewer = uk.lab.outcome(CommandName::TransitionStatutoryPeriod, &finalise(first));

    // A small team: the Owner alone prepares and finalises the next quarter.
    uk.lab.switch("O")?;
    let small_team_prepare = uk.lab.outcome(CommandName::PrepareReturn, &prepare(second));
    let small_team_blocked = uk.lab.outcome(CommandName::TransitionStatutoryPeriod, &finalise(second));
    saved(engage(&mut uk, &with(json!({
        "alternative": "Review by an external accountant, approved by the Owner on 2030-01-06 for this one-person practice.",
    }))))?;
    let small_team_with_alternative = uk.lab.outcome(CommandName::TransitionStatutoryPeriod, &finalise(second));

    Ok(json!({
        "script": "practice-acceptance",
        "note": "Acceptance case AC27 on a UK vault: return work is held without an engagement that permits it and clears its conflicts; under two people the named reviewer, not the preparer, finalises; a small team needs an approved alternative.",
        "without_engagement": without_engagement,
        "two_person_without_reviewer": two_person_without_reviewer,
        "outside_permitted_work": outside_permitted_work,
        "unresolved_conflict": unresolved_conflict,
        "resolved_conflict": resolved_conflict,
        "finalise_by_preparer": finalise_by_preparer,
        "finalise_by_named_reviewer": finalise_by_named_reviewer,
        "small_team": {
            "prepare": small_team_prepare,
            "finalise_without_alternative": small_team_blocked,
            "finalise_with_alternative": small_team_with_alternative,
        },
    }))
}

#[cfg(test)]
mod tests {
    /// AC27: practice acceptance matches its golden file.
    #[test]
    fn ac27_practice_acceptance_matches_its_golden_file() {
        let differences = crate::script::run("practice-acceptance").expect("a script");
        assert!(differences.is_empty(), "{differences:?}");
    }
}
