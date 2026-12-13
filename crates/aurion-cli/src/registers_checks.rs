//! E2 to E4: the practice registers. AC34: a critical risk holds the return until it is closed
//! with a control, test evidence, a named decision and a dated scope; naming an owner does not
//! close it. AC29: a synthetic privacy incident is recorded with its duties, decision, deadline
//! and responsible person. E4: a legal hold on attachments stops their removal.

use aurion_l4_practice::commands::vault::SaveVaultSettingArgs;
use aurion_l4_practice::commands::{CommandName, ListRegistersArgs, ReturnArgs};
use aurion_l4_practice::permissions::VaultSettingChange;
use aurion_l4_practice::registers::RegistersView;
use serde_json::{Value, json};

use crate::s11_checks::{module_two_lab, period_of, sale};
use crate::uk_checks::UkLab;

fn save(uk: &mut UkLab, key: &str, value: &Value) -> String {
    uk.lab.outcome(
        CommandName::SaveVaultSetting,
        &SaveVaultSettingArgs { change: VaultSettingChange::Setting { key: key.to_owned(), value: value.to_string() } },
    )
}

/// `practice-registers`.
pub fn practice_registers() -> Result<Value, String> {
    let mut uk = module_two_lab()?;
    uk.lab.engage()?;
    sale(&mut uk, "2030-02-01", "1000.00")?;
    let period = period_of(&mut uk, "2030-02-15")?.statutory_period_id;
    let prepare = ReturnArgs { statutory_period_id: period.to_string() };

    let risk = json!({
        "title": "VAT return figures keyed from a spreadsheet nobody checks",
        "impact": "critical",
        "affects": ["tax_returns"],
        "state": "open",
    });
    let with = |base: &Value, changes: Value| {
        let mut value = base.clone();
        if let (Some(target), Some(source)) = (value.as_object_mut(), changes.as_object()) {
            target.extend(source.clone());
        }
        value
    };
    let risk_opened = save(&mut uk, "risk.r1", &risk);
    let open_critical_holds_return = uk.lab.outcome(CommandName::PrepareReturn, &prepare);
    let owned = with(&risk, json!({"owner": "Rita Reviewer"}));
    let closed_by_assignment = save(&mut uk, "risk.r1", &with(&owned, json!({"state": "closed"})));
    let owner_named = save(&mut uk, "risk.r1", &owned);
    let still_held = uk.lab.outcome(CommandName::PrepareReturn, &prepare);
    let closed = save(&mut uk, "risk.r1", &with(&owned, json!({
        "control": "The Reviewer agrees each box to the ledger before Finalise.",
        "evidence": "Walk-through of the 2030 Q1 return on 2030-02-09, no differences.",
        "decision": "Closed by Rita Reviewer on 2030-02-09.",
        "scope_until": "2030-12-31",
        "state": "closed",
    })));
    let return_after_close = uk.lab.outcome(CommandName::PrepareReturn, &prepare);

    let incident = json!({
        "detected": "2030-02-09T10:15:00Z",
        "parties": "Synthetic client A's support bundle, addressed to synthetic client B",
        "controller_duty": "The client is the controller and decides on notification.",
        "processor_duty": "The practice tells the controller without undue delay.",
        "impact": "Names and invoice totals of synthetic client A; delivery was blocked.",
        "contained": true,
        "decision": "No delivery; the bundle was deleted; the controller was told by phone by the Owner.",
        "deadline": "2030-02-12",
        "responsible": "",
        "synthetic": true,
    });
    let incident_without_responsible = save(&mut uk, "incident.i-2030-001", &incident);
    let incident_recorded = save(&mut uk, "incident.i-2030-001", &with(&incident, json!({"responsible": "The Owner"})));

    let hold = json!({"keep_years": "6", "legal_hold": true});
    let hold_without_reason = save(&mut uk, "retention.attachments", &hold);
    let hold_recorded = save(&mut uk, "retention.attachments", &with(&hold, json!({"hold_reason": "Synthetic enquiry into the 2029 accounts"})));
    let removal_under_hold = uk.lab.outcome(CommandName::CleanUnreferencedBlobs, &json!({}));
    let hold_released = save(&mut uk, "retention.attachments", &json!({"keep_years": "6", "legal_hold": false}));
    let removal_after_release = uk.lab.outcome(CommandName::CleanUnreferencedBlobs, &json!({}));

    let registers: RegistersView = uk.lab.send(CommandName::ListRegisters, &ListRegistersArgs {})?;
    Ok(json!({
        "script": "practice-registers",
        "note": "Acceptance cases AC34 and AC29 and the E4 retention rule on a UK vault, with synthetic data only.",
        "risk": {
            "opened": risk_opened,
            "open_critical_holds_return": open_critical_holds_return,
            "closed_by_assignment_alone": closed_by_assignment,
            "owner_named": owner_named,
            "owner_named_still_holds_return": still_held,
            "closed_with_control_evidence_decision_scope": closed,
            "return_after_close": return_after_close,
        },
        "incident": {
            "without_responsible": incident_without_responsible,
            "recorded": incident_recorded,
        },
        "retention": {
            "hold_without_reason": hold_without_reason,
            "hold_recorded": hold_recorded,
            "removal_under_hold": removal_under_hold,
            "hold_released": hold_released,
            "removal_after_release": removal_after_release,
        },
        "registers": {
            "risks": registers.risks.iter().map(|entry| json!([entry.name, entry.version, entry.risk.state])).collect::<Vec<_>>(),
            "incidents": registers.incidents.iter().map(|entry| json!([entry.name, entry.version, entry.incident.contained, entry.incident.synthetic])).collect::<Vec<_>>(),
            "retention": registers.retention.iter().map(|entry| json!([entry.class, entry.version, entry.rule.legal_hold])).collect::<Vec<_>>(),
        },
    }))
}

#[cfg(test)]
mod tests {
    /// AC34, AC29 and E4: the registers match their golden file.
    #[test]
    fn the_practice_registers_match_their_golden_file() {
        let differences = crate::script::run("practice-registers").expect("a script");
        assert!(differences.is_empty(), "{differences:?}");
    }
}
