//! L5 review: `close` (S14), and from S36 `proposal` and `signoff`. The month-end checklist,
//! computed from stored data only, and the close of a month; the proposal queue, the provenance
//! colours and the human decision on a proposal. No matcher or model code yet
//! (`cargo xtask check-layers` fails on any other module). `close` uses no item of `proposal`,
//! `matcher` or `signoff`: a test asserts it.
#![forbid(unsafe_code)]

pub mod close;
pub mod matcher;
pub mod proposal;
pub mod signoff;

use aurion_l0_platform::vault_container::{MigrationUnit, unit_hash};
use aurion_l1_ledger::audit::AuditActionSpec;
use aurion_l4_practice::commands::{CommandError, Commands};

/// The text of the L5 migrations with their global numbers (D-188).
pub const MIGRATIONS: &[(u32, &str, &str)] = &[
    (
        27,
        "0027_l5_s36",
        include_str!("../migrations/0027_l5_s36.sql"),
    ),
    (
        28,
        "0028_l5_s37",
        include_str!("../migrations/0028_l5_s37.sql"),
    ),
    (
        29,
        "0029_l5_s38",
        include_str!("../migrations/0029_l5_s38.sql"),
    ),
    (
        30,
        "0030_l5_s37_match",
        include_str!("../migrations/0030_l5_s37_match.sql"),
    ),
    (
        31,
        "0031_l5_skills",
        include_str!("../migrations/0031_l5_skills.sql"),
    ),
    (
        32,
        "0032_l5_recurring",
        include_str!("../migrations/0032_l5_recurring.sql"),
    ),
    (
        33,
        "0033_l5_budgets",
        include_str!("../migrations/0033_l5_budgets.sql"),
    ),
    (
        34,
        "0034_l5_assets",
        include_str!("../migrations/0034_l5_assets.sql"),
    ),
    (
        35,
        "0035_l5_flux",
        include_str!("../migrations/0035_l5_flux.sql"),
    ),
    (
        36,
        "0036_l5_audit_review",
        include_str!("../migrations/0036_l5_audit_review.sql"),
    ),
    (
        37,
        "0037_l5_credit_risk",
        include_str!("../migrations/0037_l5_credit_risk.sql"),
    ),
    (
        38,
        "0038_l5_capital",
        include_str!("../migrations/0038_l5_capital.sql"),
    ),
    (
        39,
        "0039_l5_forecast",
        include_str!("../migrations/0039_l5_forecast.sql"),
    ),
    (
        40,
        "0040_l5_scenarios",
        include_str!("../migrations/0040_l5_scenarios.sql"),
    ),
    (
        41,
        "0041_l5_treasury",
        include_str!("../migrations/0041_l5_treasury.sql"),
    ),
    (
        42,
        "0042_l5_revenue",
        include_str!("../migrations/0042_l5_revenue.sql"),
    ),
    (
        43,
        "0043_l5_returns",
        include_str!("../migrations/0043_l5_returns.sql"),
    ),
    (
        44,
        "0044_l5_corporate_tax",
        include_str!("../migrations/0044_l5_corporate_tax.sql"),
    ),
    (
        45,
        "0045_l5_earnings_map",
        include_str!("../migrations/0045_l5_earnings_map.sql"),
    ),
    (
        46,
        "0046_l5_board_pack",
        include_str!("../migrations/0046_l5_board_pack.sql"),
    ),
    (
        47,
        "0047_l5_valuation",
        include_str!("../migrations/0047_l5_valuation.sql"),
    ),
    (
        48,
        "0048_l5_model_review",
        include_str!("../migrations/0048_l5_model_review.sql"),
    ),
    (
        49,
        "0049_l5_controls",
        include_str!("../migrations/0049_l5_controls.sql"),
    ),
    (
        50,
        "0050_l5_fair_value",
        include_str!("../migrations/0050_l5_fair_value.sql"),
    ),
    (
        51,
        "0051_l5_shareholder_returns",
        include_str!("../migrations/0051_l5_shareholder_returns.sql"),
    ),
    (
        52,
        "0052_l5_mergers",
        include_str!("../migrations/0052_l5_mergers.sql"),
    ),
    (
        53,
        "0053_l5_market_risk",
        include_str!("../migrations/0053_l5_market_risk.sql"),
    ),
    (
        54,
        "0054_l5_risk_lab",
        include_str!("../migrations/0054_l5_risk_lab.sql"),
    ),
    (
        56,
        "0056_l5_benchmarks",
        include_str!("../migrations/0056_l5_benchmarks.sql"),
    ),
    (
        57,
        "0057_l5_transfer_pricing",
        include_str!("../migrations/0057_l5_transfer_pricing.sql"),
    ),
    (
        58,
        "0058_l5_sealed_ledger",
        include_str!("../migrations/0058_l5_sealed_ledger.sql"),
    ),
    (
        59,
        "0059_l5_consolidation",
        include_str!("../migrations/0059_l5_consolidation.sql"),
    ),
];

/// The L5 migrations as the units `l0.vault_container.migrate` applies.
#[must_use]
pub fn migration_units() -> Vec<MigrationUnit> {
    MIGRATIONS
        .iter()
        .map(|(number, _, text)| {
            let statements = vec![(*text).to_owned()];
            MigrationUnit {
                owning_layer: "l5".to_owned(),
                number: *number,
                sha256: unit_hash(&statements),
                statements,
            }
        })
        .collect()
}

/// The audit codes L5 writes, declared to L1 and registered by the composition root.
#[must_use]
pub fn audit_action_specs() -> Vec<AuditActionSpec> {
    [
        "PROPOSAL_CREATED",
        "PROPOSAL_DECIDED",
        "BATCH_APPROVED",
        "BATCH_REVERSED",
    ]
    .iter()
    .map(|code| AuditActionSpec::Action {
        code: (*code).to_owned(),
        declared_by: "aurion-l5-review".to_owned(),
    })
    .collect()
}

/// Registers everything L5 adds to the registry: its migrations, its audit codes and its commands.
///
/// # Errors
/// `DuplicateCommand` when a command is already registered, or the error of registering the
/// migrations.
pub fn register(commands: &mut Commands) -> Result<(), CommandError> {
    commands.register_migrations(migration_units())?;
    commands.register_audit_actions(audit_action_specs());
    close::register(commands)?;
    proposal::register(commands)?;
    matcher::register(commands)?;
    matcher::register_matches(commands)?;
    matcher::register_skills(commands)?;
    matcher::register_recurring(commands)?;
    matcher::register_budgets(commands)?;
    matcher::register_assets(commands)?;
    matcher::register_flux(commands)?;
    matcher::register_journal_audit(commands)?;
    matcher::register_credit_risk(commands)?;
    matcher::register_capital(commands)?;
    matcher::register_forecast(commands)?;
    matcher::register_scenarios(commands)?;
    matcher::register_treasury(commands)?;
    matcher::register_revenue(commands)?;
    matcher::register_returns(commands)?;
    matcher::register_corporate_tax(commands)?;
    matcher::register_earnings(commands)?;
    matcher::register_board_pack(commands)?;
    matcher::register_valuation(commands)?;
    matcher::register_model_reviews(commands)?;
    matcher::register_controls(commands)?;
    matcher::register_fair_value(commands)?;
    matcher::register_shareholder_returns(commands)?;
    matcher::register_mergers(commands)?;
    matcher::register_market_risk(commands)?;
    matcher::register_risk_lab(commands)?;
    matcher::register_benchmarks(commands)?;
    matcher::register_transfer_pricing(commands)?;
    matcher::register_sealed_ledger(commands)?;
    matcher::register_consolidation(commands)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    fn sources(dir: &Path, found: &mut Vec<(String, String)>) {
        for entry in fs::read_dir(dir).expect("reads the folder").flatten() {
            let path = entry.path();
            if path.is_dir() {
                sources(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                let text = fs::read_to_string(&path).expect("reads a source file");
                found.push((path.display().to_string(), text));
            }
        }
    }

    /// From S36: `close` uses no item of `proposal`, `matcher` or `signoff`. The close of a month
    /// is built from stored data alone and works with no proposal in the vault.
    #[test]
    fn close_uses_no_item_of_proposal_matcher_or_signoff() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut found = Vec::new();
        sources(&root.join("close"), &mut found);
        found.push((
            "close.rs".to_owned(),
            fs::read_to_string(root.join("close.rs")).expect("reads close.rs"),
        ));
        assert!(found.len() > 5, "the close sources were not found");
        for (name, text) in found {
            for (number, line) in text.lines().enumerate() {
                let code = line.split("//").next().unwrap_or("");
                for module in ["proposal", "matcher", "signoff"] {
                    assert!(
                        !code.contains(&format!("{module}::"))
                            && !code.contains(&format!("crate::{module}"))
                            && !code.contains(&format!("super::{module}")),
                        "{name}:{} uses {module}: {line}",
                        number + 1
                    );
                }
            }
        }
    }
}
