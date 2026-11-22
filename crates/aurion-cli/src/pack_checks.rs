//! The checks of S09 on the cartridge runtime: INV-C01, C02, C03, C07 and C08, and the
//! pack cases of INV-L15 (`PolicySource` Pack and the long-year cases), written from the
//! rows of 07_INVARIANTS.md and driven through `l4.commands.dispatch`.
//!
//! Every check works on a fresh temporary vault created with the test cartridge TP, whose
//! packs are signed with the public test key (RFC 8032 TEST 1) and verified against the
//! test key set, never against a `test-keys` build. INV-C05, C09 and C11 are static rows
//! read from the report of `cargo xtask check-all`.

use std::path::PathBuf;

use aurion_l1_ledger::UtcTimestamp;
use aurion_l1_ledger::period::{LedgerPolicy, LongYearKind};
use aurion_l4_practice::commands::args::{
    CreateFiscalYearArgs, LedgerPolicyArgs, ListAccountsArgs,
};
use aurion_l4_practice::commands::vault::SaveVaultSettingArgs;
use aurion_l4_practice::commands::{
    CommandName, InstallPackArgs, ListPacksArgs, PackRef, PackView, PinPackSetArgs, PinReceiptView,
    RuleInForceArgs, RuleVersionSetView,
};
use aurion_l4_practice::permissions::{Role, VaultSettingChange};
use serde_json::Value;
use tempfile::TempDir;

use crate::compose::FreshLedger;
use crate::harness::{Binding, Slice};
use crate::pack_tool::{self, CHART_CODES, VARIANTS};
use crate::period_checks::Lab;

macro_rules! ensure {
    ($condition:expr, $($cause:tt)+) => {
        if !$condition {
            return Err(format!($($cause)+));
        }
    };
}

/// The runtime rows of S09 that this module binds.
pub const BINDINGS: &[Binding] = &[
    Binding {
        id: "INV-C01",
        check: inv_c01,
    },
    Binding {
        id: "INV-C02",
        check: inv_c02,
    },
    Binding {
        id: "INV-C03",
        check: inv_c03,
    },
    Binding {
        id: "INV-C07",
        check: inv_c07,
    },
    Binding {
        id: "INV-C08",
        check: inv_c08,
    },
];

fn utc(text: &str) -> Result<UtcTimestamp, String> {
    text.parse()
        .map_err(|error| format!("{text} is not a UTC time: {error}"))
}

/// The folder that holds the pack files of one check.
pub(crate) struct Incoming {
    dir: TempDir,
}

impl Incoming {
    pub(crate) fn new() -> Result<Incoming, String> {
        Ok(Incoming {
            dir: tempfile::tempdir().map_err(|error| format!("no folder for packs: {error}"))?,
        })
    }

    /// Writes `bytes` as `name` and returns the path.
    pub(crate) fn write(&self, name: &str, bytes: &[u8]) -> Result<PathBuf, String> {
        let path = self.dir.path().join(name);
        std::fs::write(&path, bytes).map_err(|error| format!("{name}: {error}"))?;
        Ok(path)
    }

    /// Writes the pack `name` of the pack tool.
    pub(crate) fn tool_pack(&self, name: &str) -> Result<PathBuf, String> {
        let bytes = pack_tool::named(name).ok_or_else(|| format!("no test pack {name}"))?;
        self.write(&format!("{name}.aurpack"), &bytes)
    }
}

/// A lab on a vault created with TP pack 1 pinned.
pub(crate) fn tp_lab(incoming: &Incoming) -> Result<Lab, String> {
    let first = incoming.tool_pack("tp-1")?;
    let fresh = FreshLedger::new_with_cartridge(utc("2030-01-01T09:00:00Z")?, &[&first], "tp")?;
    Lab::around(fresh)
}

fn install(lab: &mut Lab, path: &std::path::Path) -> String {
    lab.outcome(
        CommandName::InstallPack,
        &InstallPackArgs {
            path: path.display().to_string(),
        },
    )
}

fn pin(lab: &mut Lab, pack_version: u64) -> String {
    lab.outcome(
        CommandName::PinPackSet,
        &PinPackSetArgs {
            packs: vec![PackRef {
                cartridge_id: "tp".to_owned(),
                pack_version,
            }],
        },
    )
}

fn in_force(lab: &mut Lab, rule: &str, on: &str) -> Result<RuleVersionSetView, String> {
    lab.send(
        CommandName::RuleInForce,
        &RuleInForceArgs {
            rule_ids: vec![rule.to_owned()],
            date: on.to_owned(),
        },
    )
}

fn rule_code(lab: &mut Lab, rule: &str, on: &str) -> String {
    lab.outcome(
        CommandName::RuleInForce,
        &RuleInForceArgs {
            rule_ids: vec![rule.to_owned()],
            date: on.to_owned(),
        },
    )
}

/// INV-C01 backdate_uses_old_rule_version: the vault pinned to TP pack 1 resolves
/// `rate.standard` at 2030-06-30 to V1 and at 2030-07-01 to V2. The resolver takes no
/// clock. The part that posts an invoice dated 2030-06-30 arrives with S10.
pub fn inv_c01(_slice: Slice) -> Result<(), String> {
    let incoming = Incoming::new()?;
    let mut lab = tp_lab(&incoming)?;
    let before = in_force(&mut lab, "rate.standard", "2030-06-30")?;
    let after = in_force(&mut lab, "rate.standard", "2030-07-01")?;
    let (v1, v2) = (&before.versions[0], &after.versions[0]);
    ensure!(
        v1.version == 1,
        "2030-06-30 resolves to V{}, not V1",
        v1.version
    );
    ensure!(
        v2.version == 2,
        "2030-07-01 resolves to V{}, not V2",
        v2.version
    );
    ensure!(
        v1.payload.contains("0.20") && v2.payload.contains("0.05"),
        "the rates are {} and {}",
        v1.payload,
        v2.payload
    );
    ensure!(
        v1.pack_version == v2.pack_version,
        "the two versions come from different packs"
    );
    // The resolver takes no clock: the same answer a year later, and a day earlier.
    lab.at("2031-06-01T09:00:00Z")?;
    let again = in_force(&mut lab, "rate.standard", "2030-06-30")?;
    ensure!(
        again.versions[0].version == 1,
        "the clock changed the version in force"
    );
    // The vault holds its own copy of every rule version of the pinned pack (D-78).
    let copies = lab.count(
        "SELECT COUNT(*) FROM l3_rule_version WHERE cartridge_id = 'tp' AND pack_version = 1",
    )?;
    ensure!(
        copies == 4,
        "the vault holds {copies} rule versions of the pinned pack, not 4"
    );
    Ok(())
}

/// What a refused pack leaves behind: the code it is refused with.
pub struct Refusal {
    /// The variant letter, `a` to `m`.
    pub letter: char,
    /// The refusal code.
    pub code: String,
}

/// What the variants of INV-C02 left behind after they were refused.
pub struct Tampered {
    /// Each variant with its refusal code.
    pub refusals: Vec<Refusal>,
    /// Packs listed as installed at the end.
    pub packs_listed: usize,
    /// Audit rows the refusals added to the vault.
    pub audit_rows_added: usize,
    /// Pin sets in the vault at the end.
    pub pin_sets: i64,
}

/// Installs each variant of INV-C02 in a vault pinned to TP pack 1 and returns the
/// refusal codes, after checking that each refusal left the vault and the pack folder
/// as they were.
pub fn tampered_pack_refusals() -> Result<Tampered, String> {
    let incoming = Incoming::new()?;
    let mut lab = tp_lab(&incoming)?;
    let audit_before = lab.audit_actions()?;
    let pin_sets_before = lab.count("SELECT COUNT(*) FROM l3_pin_set")?;
    let packs_before = lab.count("SELECT COUNT(*) FROM l3_pack_version")?;
    let listed: Vec<PackView> = lab.send(CommandName::ListPacks, &ListPacksArgs::default())?;
    ensure!(
        listed.len() == 1,
        "{} packs are installed, not 1",
        listed.len()
    );
    let mut refusals = Vec::new();
    for (letter, _) in VARIANTS {
        let path = incoming.tool_pack(&format!("variant-{letter}"))?;
        let code = install(&mut lab, &path);
        let listed: Vec<PackView> = lab.send(CommandName::ListPacks, &ListPacksArgs::default())?;
        ensure!(
            listed.len() == 1,
            "variant {letter}: a refused pack is listed"
        );
        ensure!(
            lab.audit_actions()? == audit_before,
            "variant {letter}: the refusal wrote an audit row"
        );
        ensure!(
            lab.count("SELECT COUNT(*) FROM l3_pin_set")? == pin_sets_before,
            "variant {letter}: the pin set changed"
        );
        ensure!(
            lab.count("SELECT COUNT(*) FROM l3_pack_version")? == packs_before,
            "variant {letter}: the refusal wrote a pack version into the vault"
        );
        refusals.push(Refusal { letter, code });
    }
    let listed: Vec<PackView> = lab.send(CommandName::ListPacks, &ListPacksArgs::default())?;
    Ok(Tampered {
        refusals,
        packs_listed: listed.len(),
        audit_rows_added: lab.audit_actions()?.len() - audit_before.len(),
        pin_sets: lab.count("SELECT COUNT(*) FROM l3_pin_set")?,
    })
}

/// INV-C02 unsigned_or_tampered_pack_is_refused, variants (a) to (m); the release-build
/// case is the `xtask` report entry of the same id.
pub fn inv_c02(_slice: Slice) -> Result<(), String> {
    let tampered = tampered_pack_refusals()?;
    for (refusal, (letter, code)) in tampered.refusals.iter().zip(VARIANTS) {
        ensure!(
            refusal.letter == letter && refusal.code == code,
            "variant {letter} is refused with {}, not {code}",
            refusal.code
        );
    }
    // The valid pack loads, and installing it twice is the one other refusal.
    let incoming = Incoming::new()?;
    let mut lab = tp_lab(&incoming)?;
    let again = incoming.tool_pack("tp-1")?;
    ensure!(
        install(&mut lab, &again) == "PackVersionExists",
        "installing a version twice is not refused"
    );
    Ok(())
}

/// INV-C03 pack_update_mutates_no_posting, at L3 and L4: a Preparer's upgrade is
/// refused, the Owner's replaces the pin set atomically, and nothing posted moves.
pub fn inv_c03(_slice: Slice) -> Result<(), String> {
    let incoming = Incoming::new()?;
    let mut lab = tp_lab(&incoming)?;
    lab.at("2030-01-02T09:00:00Z")?;
    lab.js()?;
    let digest = lab.digest()?;
    let second = incoming.tool_pack("tp-2")?;
    ensure!(
        install(&mut lab, &second) == "ok",
        "pack 2 is not installed"
    );
    ensure!(
        lab.digest()? == digest,
        "installing a pack changed the ledger"
    );
    ensure!(
        lab.count("SELECT COUNT(*) FROM l3_pin_set")? == 1,
        "installing a pack changed the pin set"
    );

    lab.add_users()?;
    lab.switch("P")?;
    ensure!(
        pin(&mut lab, 2) == "RedLine",
        "a Preparer upgraded the pin set"
    );
    lab.switch("O")?;
    ensure!(
        lab.count("SELECT COUNT(*) FROM l3_pin_set")? == 1,
        "the refused upgrade left a pin set"
    );
    let pinned_before = lab
        .audit_actions()?
        .iter()
        .filter(|row| row.1 == "PACK_PINNED")
        .count();

    let receipt: PinReceiptView = lab.send(
        CommandName::PinPackSet,
        &PinPackSetArgs {
            packs: vec![PackRef {
                cartridge_id: "tp".to_owned(),
                pack_version: 2,
            }],
        },
    )?;
    ensure!(
        receipt.pin_set_id == 2,
        "the upgrade is pin set {}",
        receipt.pin_set_id
    );
    let pinned_after = lab
        .audit_actions()?
        .iter()
        .filter(|row| row.1 == "PACK_PINNED")
        .count();
    ensure!(
        pinned_after == pinned_before + 1,
        "the upgrade wrote {} PACK_PINNED rows",
        pinned_after - pinned_before
    );
    ensure!(
        lab.digest()? == digest,
        "the upgrade changed what was posted"
    );
    ensure!(
        lab.count("SELECT COUNT(*) FROM l3_rule_version WHERE pack_version = 1")? == 4,
        "the vault lost its copy of the rule versions of pack 1"
    );
    // The backdated V3 of pack 2 is in force on 2030-05-10; pack 1's copy is kept.
    let may = in_force(&mut lab, "rate.standard", "2030-05-10")?;
    ensure!(
        may.versions[0].version == 3 && may.versions[0].pack_version == 2 && may.pin_set_id == 2,
        "2030-05-10 resolves to V{} of pack {}",
        may.versions[0].version,
        may.versions[0].pack_version
    );
    // The drift report is empty until S10 posts cartridge components.
    let drift: aurion_l4_practice::commands::DriftReportView = lab.send(
        CommandName::DriftReport,
        &aurion_l4_practice::commands::DriftReportArgs {
            previous_pin_set: 1,
            current_pin_set: 2,
        },
    )?;
    ensure!(
        drift.documents.is_empty(),
        "the drift report names documents before S10"
    );
    Ok(())
}

/// The accounts of a vault, by code.
fn account_codes(lab: &mut Lab) -> Result<Vec<String>, String> {
    let accounts: Vec<aurion_l1_ledger::chart::Account> =
        lab.send(CommandName::ListAccounts, &ListAccountsArgs::default())?;
    let mut codes: Vec<String> = accounts.into_iter().map(|account| account.code).collect();
    codes.sort();
    Ok(codes)
}

/// INV-C07 single_country_setup_loads_no_unified_accounts: a cartridge vault created with
/// the setup answers no, no and one with yes, yes both hold exactly the template's chart.
/// The notice of the yes, yes answers is a screen and is looked at in the app.
pub fn inv_c07(_slice: Slice) -> Result<(), String> {
    let incoming = Incoming::new()?;
    let first = incoming.tool_pack("tp-1")?;
    let start = utc("2030-01-01T09:00:00Z")?;
    let mut expected: Vec<String> = CHART_CODES.iter().map(|code| (*code).to_owned()).collect();
    expected.sort();
    let mut journal_sets = Vec::new();
    for (unified, answers) in [
        (false, r#"{"multi_country":false,"multi_currency":false}"#),
        (true, r#"{"multi_country":true,"multi_currency":true}"#),
    ] {
        let fresh = if unified {
            FreshLedger::new_with_cartridge_unified_answers(start, &[&first], "tp")?
        } else {
            FreshLedger::new_with_cartridge(start, &[&first], "tp")?
        };
        let mut lab = Lab::around(fresh)?;
        ensure!(
            lab.fresh.session.role == Role::Owner,
            "the creating user is not the Owner"
        );
        ensure!(
            account_codes(&mut lab)? == expected,
            "the chart of the {answers} vault is not the template"
        );
        for banned in ["FxRealisation", "Revaluation", "Elimination"] {
            let named = lab.count(&format!(
                "SELECT COUNT(*) FROM l1_account_version WHERE name LIKE '%{banned}%'"
            ))?;
            ensure!(named == 0, "the {answers} vault offers {banned}");
        }
        let recorded: String = lab
            .fresh
            .raw()?
            .query_row(
                "SELECT value FROM l4_vault_setting_version WHERE setting_key = 'setup_answers'",
                [],
                |row| row.get(0),
            )
            .map_err(|error| format!("the setup answers: {error}"))?;
        let recorded: Value = serde_json::from_str(&recorded).map_err(|error| error.to_string())?;
        let wanted: Value = serde_json::from_str(answers).map_err(|error| error.to_string())?;
        ensure!(
            recorded == wanted,
            "the setup answers are {recorded}, not {wanted}"
        );
        lab.at("2030-01-05T09:00:00Z")?;
        lab.journal("2030-01-05", "1010", "3000", "10.00", false)?
            .map_err(|code| format!("a journal is refused: {code}"))?;
        let foreign = lab.count(
            "SELECT COUNT(*) FROM l1_posting WHERE txn_currency IS NOT NULL OR txn_amount_minor IS NOT NULL",
        )?;
        ensure!(
            foreign == 0,
            "the {answers} vault stores a transaction currency"
        );
        let mut journals: Vec<String> = {
            let raw = lab.fresh.raw()?;
            let mut statement = raw
                .prepare("SELECT code FROM l1_journal ORDER BY code")
                .map_err(|error| error.to_string())?;
            let rows = statement
                .query_map([], |row| row.get::<_, String>(0))
                .map_err(|error| error.to_string())?;
            rows.collect::<Result<Vec<_>, _>>()
                .map_err(|error| error.to_string())?
        };
        journals.sort();
        journal_sets.push(journals);
    }
    ensure!(
        journal_sets[0] == journal_sets[1],
        "the two vaults hold different journals"
    );
    Ok(())
}

/// INV-C08 no_rule_in_force_fails_closed: `rate.reduced` resolves to nothing before its
/// first version and after its tombstone, and no other version is substituted.
pub fn inv_c08(_slice: Slice) -> Result<(), String> {
    let incoming = Incoming::new()?;
    let mut lab = tp_lab(&incoming)?;
    for (start, end) in [("2029-01-01", "2029-12-31"), ("2030-01-01", "2030-12-31")] {
        let outcome = lab.create_year(start, end, false)?;
        ensure!(
            outcome == "ok",
            "the year {start} is refused with {outcome}"
        );
    }
    for on in ["2029-12-31", "2030-10-01", "2031-06-01"] {
        let code = rule_code(&mut lab, "rate.reduced", on);
        ensure!(
            code == "NoRuleInForce",
            "rate.reduced on {on} is {code}, not NoRuleInForce"
        );
    }
    ensure!(
        rule_code(&mut lab, "rate.reduced", "2030-09-30") == "ok",
        "rate.reduced on 2030-09-30 is not in force"
    );
    ensure!(
        rule_code(&mut lab, "rate.nowhere", "2030-06-01") == "NoRuleInForce",
        "an unknown rule is not refused"
    );
    Ok(())
}

/// The pack cases of INV-L15: the long-year cases of a pack policy, a pack whose policy
/// differs changes no policy until the Owner's upgrade, and an upgrade that relaxes the
/// policy in force is refused whole (D-194).
pub fn l15_pack_cases() -> Result<(), String> {
    let incoming = Incoming::new()?;
    let mut lab = tp_lab(&incoming)?;
    let policy_rows = |lab: &Lab| -> Result<i64, String> {
        lab.count("SELECT COUNT(*) FROM l1_audit_event WHERE action = 'POLICY_CHANGED'")
    };
    let in_force_policy = |lab: &mut Lab| -> Result<LedgerPolicy, String> {
        lab.send(CommandName::LedgerPolicy, &LedgerPolicyArgs::default())
    };
    let first = in_force_policy(&mut lab)?;
    ensure!(
        first.max_year_months == 12,
        "the pack policy allows {} months",
        first.max_year_months
    );

    let year = |kind: Option<LongYearKind>| -> Result<CreateFiscalYearArgs, String> {
        Ok(CreateFiscalYearArgs {
            start: "2030-01-01".parse().map_err(|error| format!("{error}"))?,
            end: "2031-06-30".parse().map_err(|error| format!("{error}"))?,
            adjustment_period: false,
            long_year: kind,
        })
    };
    let before = policy_rows(&lab)?;
    ensure!(
        lab.outcome(CommandName::CreateFiscalYear, &year(None)?) == "YearTooLong",
        "an 18-month year with no exception is not refused"
    );
    ensure!(
        lab.outcome(
            CommandName::CreateFiscalYear,
            &year(Some(LongYearKind::Cessation))?
        ) == "LongYearExceptionNotAllowed",
        "a kind the policy does not list is not refused"
    );
    ensure!(
        policy_rows(&lab)? == before,
        "a refusal wrote POLICY_CHANGED"
    );
    ensure!(
        lab.outcome(
            CommandName::CreateFiscalYear,
            &year(Some(LongYearKind::FirstYear))?
        ) == "ok",
        "a listed kind does not accept the longer year"
    );
    ensure!(
        policy_rows(&lab)? == before + 1,
        "the longer year wrote {} POLICY_CHANGED rows, not 1",
        policy_rows(&lab)? - before
    );

    // A pack whose policy is tighter: installing it changes no policy; the Owner's upgrade
    // adds one dated version and one POLICY_CHANGED row.
    let tighter = br#"{"year_reopen_allowed":true,"adjustment_period_allowed":true,
        "lock_move_back_allowed":true,"back_posting_limit":"refused_after_following_period_ends",
        "max_year_months":12,"long_year_exceptions":[{"kind":"first_year","max_months":18}]}"#;
    let three = incoming.write(
        "tp-3.aurpack",
        &pack_tool::tp_pack_policy(3, pack_tool::RULES_1, tighter).build(),
    )?;
    ensure!(install(&mut lab, &three) == "ok", "pack 3 is not installed");
    ensure!(
        in_force_policy(&mut lab)? == first,
        "installing a pack changed the policy"
    );
    let versions = lab.count("SELECT COUNT(*) FROM l1_ledger_policy_version")?;
    let rows = policy_rows(&lab)?;
    ensure!(
        pin(&mut lab, 3) == "ok",
        "the Owner's upgrade to the tighter pack is refused"
    );
    ensure!(
        lab.count("SELECT COUNT(*) FROM l1_ledger_policy_version")? == versions + 1,
        "the upgrade did not add one dated policy version"
    );
    ensure!(
        policy_rows(&lab)? == rows + 1,
        "the upgrade did not write one POLICY_CHANGED row"
    );

    // A pack that relaxes the policy in force: the whole upgrade is refused.
    let looser = br#"{"year_reopen_allowed":true,"adjustment_period_allowed":true,
        "lock_move_back_allowed":true,"back_posting_limit":"none",
        "max_year_months":12,"long_year_exceptions":[{"kind":"first_year","max_months":18}]}"#;
    let four = incoming.write(
        "tp-4.aurpack",
        &pack_tool::tp_pack_policy(4, pack_tool::RULES_1, looser).build(),
    )?;
    ensure!(install(&mut lab, &four) == "ok", "pack 4 is not installed");
    let pin_sets = lab.count("SELECT COUNT(*) FROM l3_pin_set")?;
    let audit = lab.audit_actions()?;
    let before_refusal = in_force_policy(&mut lab)?;
    let code = pin(&mut lab, 4);
    ensure!(
        code == "RelaxationRefused",
        "a relaxing upgrade is {code}, not RelaxationRefused"
    );
    ensure!(
        lab.count("SELECT COUNT(*) FROM l3_pin_set")? == pin_sets,
        "the refused upgrade left a pin set"
    );
    ensure!(
        lab.audit_actions()? == audit,
        "the refused upgrade wrote an audit row"
    );
    ensure!(
        in_force_policy(&mut lab)? == before_refusal,
        "the refused upgrade changed the policy"
    );
    Ok(())
}

/// The three cases of `s09-configuration`: the outcomes, in order.
pub fn configuration_cases() -> Result<Vec<(String, String)>, String> {
    let incoming = Incoming::new()?;
    let mut lab = tp_lab(&incoming)?;
    lab.add_users()?;
    let setting = |key: &str, value: &str| SaveVaultSettingArgs {
        change: VaultSettingChange::CartridgeSetting {
            cartridge_id: "tp".to_owned(),
            key: key.to_owned(),
            value: value.to_owned(),
        },
    };
    let policy_rows = |lab: &Lab| -> Result<usize, String> {
        Ok(lab
            .audit_actions()?
            .iter()
            .filter(|row| row.1 == "POLICY_CHANGED")
            .count())
    };
    let mut results = Vec::new();
    // Outside the pack's schema: refused, whoever asks.
    let outside = lab.outcome(CommandName::SaveVaultSetting, &setting("nothing", "x"));
    results.push(("a key the schema does not declare".to_owned(), outside));
    let wrong = lab.outcome(CommandName::SaveVaultSetting, &setting("cash", "maybe"));
    results.push(("a value of the wrong kind".to_owned(), wrong));
    // A valid value by a Preparer: refused, nothing written.
    let rows = policy_rows(&lab)?;
    lab.switch("P")?;
    let preparer = lab.outcome(CommandName::SaveVaultSetting, &setting("cash", "true"));
    results.push(("a valid value by a Preparer".to_owned(), preparer));
    lab.switch("O")?;
    results.push((
        "POLICY_CHANGED rows written by the refusals".to_owned(),
        (policy_rows(&lab)? - rows).to_string(),
    ));
    // A valid value by the Owner: saved, one POLICY_CHANGED row.
    let owner = lab.outcome(CommandName::SaveVaultSetting, &setting("cash", "true"));
    results.push(("a valid value by the Owner".to_owned(), owner));
    results.push((
        "POLICY_CHANGED rows written by the Owner".to_owned(),
        (policy_rows(&lab)? - rows).to_string(),
    ));
    Ok(results)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_rows_of_s09_pass() {
        for (name, check) in [
            ("INV-C01", inv_c01 as fn(Slice) -> Result<(), String>),
            ("INV-C02", inv_c02),
            ("INV-C03", inv_c03),
            ("INV-C07", inv_c07),
            ("INV-C08", inv_c08),
        ] {
            let slice = Slice::parse("S09").expect("a slice");
            assert_eq!(check(slice), Ok(()), "{name}");
        }
    }

    #[test]
    fn the_pack_cases_of_l15_pass() {
        assert_eq!(l15_pack_cases(), Ok(()));
    }

    #[test]
    fn the_configuration_cases_are_as_the_blueprint_says() {
        let cases = configuration_cases().expect("cases");
        let codes: Vec<&str> = cases.iter().map(|case| case.1.as_str()).collect();
        assert_eq!(
            codes,
            [
                "ConfigurationInvalid",
                "ConfigurationInvalid",
                "RedLine",
                "0",
                "ok",
                "1"
            ]
        );
    }
}
