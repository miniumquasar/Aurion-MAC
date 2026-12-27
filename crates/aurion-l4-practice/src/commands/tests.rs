//! Tests of the command registry, of `dispatch`, and of the S01 handlers
//! that L4 owns, each through `dispatch`.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use aurion_l1_ledger::audit::{
    AuditFilter, AuditRange, MasterDataReceipt, list_events, verify_chain,
};
use aurion_l1_ledger::chart::Account;
use aurion_l1_ledger::journal::ManualJournalDraftView;
use aurion_l1_ledger::posting::{CommitReceipt, DocumentView, TrialBalance};
use serde_json::{Value, json};

use super::*;
use crate::testing::{FixedClock, TestFile, composed};

/// A handler that counts its calls and answers with what it was given.
struct Echo {
    calls: Arc<AtomicUsize>,
}

impl CommandHandler for Echo {
    fn handle(
        &self,
        session: Option<&mut Session>,
        payload: &CommandPayload,
        clock: &dyn Clock,
    ) -> Result<CommandOutcome, CommandError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Ok(CommandOutcome(json!({
            "session": session.map(|session| session.session_id().to_owned()),
            "payload": payload.0,
            "now": clock.now().to_string(),
            "today": clock.today().0.to_string(),
        })))
    }
}

fn echo() -> (Box<dyn CommandHandler + Send>, Arc<AtomicUsize>) {
    let calls = Arc::new(AtomicUsize::new(0));
    (
        Box::new(Echo {
            calls: Arc::clone(&calls),
        }),
        calls,
    )
}

fn spec(name: CommandName, pre_session: bool, feature_tag: FeatureTag) -> CommandSpec {
    CommandSpec {
        name,
        roles: &[Role::Owner],
        feature_tag,
        pre_session,
    }
}

fn request(command: CommandName, session_id: Option<&str>, payload: Value) -> CommandRequest {
    CommandRequest {
        session_id: session_id.map(str::to_owned),
        command,
        payload: CommandPayload(payload),
    }
}

fn clocked() -> Commands {
    let mut commands = Commands::new();
    commands.set_clock(Box::new(FixedClock::at("2030-01-05T09:00:00Z")));
    commands
}

fn code(response: &CommandResponse) -> &str {
    response.result.as_ref().expect_err("an error").code()
}

#[test]
fn a_command_without_a_handler_is_unknown() {
    let mut commands = clocked();
    let response = commands.dispatch(request(CommandName::ListAccounts, None, json!({})));
    assert_eq!(code(&response), "UnknownCommand");
    assert_eq!(response.events, Vec::new());
}

#[test]
fn a_command_is_registered_once() {
    let mut commands = clocked();
    let (first, first_calls) = echo();
    let (second, second_calls) = echo();
    let name = commands
        .register(
            spec(CommandName::Selfcheck, true, FeatureTag::OfflineOk),
            first,
        )
        .expect("registers");
    assert_eq!(name, CommandName::Selfcheck);
    assert_eq!(
        commands.register(
            spec(CommandName::Selfcheck, true, FeatureTag::OfflineOk),
            second
        ),
        Err(CommandError::DuplicateCommand)
    );

    // The first handler stays.
    let response = commands.dispatch(request(CommandName::Selfcheck, None, json!({})));
    assert!(response.result.is_ok());
    assert_eq!(first_calls.load(Ordering::SeqCst), 1);
    assert_eq!(second_calls.load(Ordering::SeqCst), 0);
}

#[test]
fn a_pre_session_command_runs_without_a_session() {
    let mut commands = clocked();
    let (handler, calls) = echo();
    commands
        .register(
            spec(CommandName::Selfcheck, true, FeatureTag::OfflineOk),
            handler,
        )
        .expect("registers");

    let response = commands.dispatch(request(
        CommandName::Selfcheck,
        None,
        json!({"a": [1, "b"]}),
    ));
    let outcome = response.result.expect("an outcome");
    assert_eq!(
        outcome.0,
        json!({
            "session": null,
            "payload": {"a": [1, "b"]},
            "now": "2030-01-05T09:00:00Z",
            "today": "2030-01-05",
        }),
        "the payload reaches the handler unread, with the clock"
    );
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    assert_eq!(response.events, Vec::new());
}

#[test]
fn every_other_command_needs_a_live_session() {
    let file = TestFile::new();
    let mut commands = clocked();
    let (handler, calls) = echo();
    commands
        .register(
            spec(CommandName::ListAccounts, false, FeatureTag::OfflineOk),
            handler,
        )
        .expect("registers");

    let response = commands.dispatch(request(CommandName::ListAccounts, None, json!({})));
    assert_eq!(code(&response), "NoSession");
    let response = commands.dispatch(request(
        CommandName::ListAccounts,
        Some("session-none"),
        json!({}),
    ));
    assert_eq!(code(&response), "NoSession");
    assert_eq!(
        calls.load(Ordering::SeqCst),
        0,
        "refused before the handler"
    );

    let view = commands.attach_session(file.session());
    assert!(commands.session_mut(&view.session_id).is_some());
    assert!(commands.session_mut("session-none").is_none());
    let response = commands.dispatch(request(
        CommandName::ListAccounts,
        Some(&view.session_id),
        json!({}),
    ));
    let outcome = response.result.expect("an outcome");
    assert_eq!(outcome.0["session"], json!(view.session_id));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn each_request_runs_in_the_session_it_names() {
    let (first_file, second_file) = (TestFile::new(), TestFile::new());
    let mut commands = clocked();
    let (handler, _calls) = echo();
    commands
        .register(
            spec(CommandName::ListAccounts, false, FeatureTag::OfflineOk),
            handler,
        )
        .expect("registers");
    let first = commands.attach_session(first_file.session());
    let second = commands.attach_session(second_file.session());
    assert_ne!(first.session_id, second.session_id);
    for view in [&first, &second] {
        let response = commands.dispatch(request(
            CommandName::ListAccounts,
            Some(&view.session_id),
            json!({}),
        ));
        assert_eq!(
            response.result.expect("an outcome").0["session"],
            json!(view.session_id)
        );
    }
}

#[test]
fn a_command_that_needs_the_network_is_refused_before_its_handler() {
    let file = TestFile::new();
    let mut commands = clocked();
    let (handler, calls) = echo();
    commands
        .register(
            spec(CommandName::ListAccounts, false, FeatureTag::NeedsNetwork),
            handler,
        )
        .expect("registers");
    let view = commands.attach_session(file.session());
    let response = commands.dispatch(request(
        CommandName::ListAccounts,
        Some(&view.session_id),
        json!({}),
    ));
    assert_eq!(code(&response), "FeatureNeedsNetwork");
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn without_a_clock_no_handler_runs() {
    let mut commands = Commands::new();
    let (handler, calls) = echo();
    commands
        .register(
            spec(CommandName::Selfcheck, true, FeatureTag::OfflineOk),
            handler,
        )
        .expect("registers");
    let response = commands.dispatch(request(CommandName::Selfcheck, None, json!({})));
    assert_eq!(code(&response), "ClockNotSet");
    assert_eq!(calls.load(Ordering::SeqCst), 0);

    commands.set_clock(Box::new(FixedClock::at("2030-01-05T09:00:00Z")));
    let response = commands.dispatch(request(CommandName::Selfcheck, None, json!({})));
    assert!(response.result.is_ok());
}

#[test]
fn selfcheck_returns_the_report_of_the_registered_handler() {
    struct Report;
    impl CommandHandler for Report {
        fn handle(
            &self,
            session: Option<&mut Session>,
            payload: &CommandPayload,
            _clock: &dyn Clock,
        ) -> Result<CommandOutcome, CommandError> {
            assert!(session.is_none(), "selfcheck is pre-session");
            let SelfcheckRequest {} = payload.read()?;
            CommandOutcome::of(&SelfcheckReport {
                slice: "S01".to_owned(),
                rows: vec![SelfcheckRow {
                    id: "INV-L01".to_owned(),
                    name: "debits_equal_credits_on_every_commit".to_owned(),
                    first: "S01".to_owned(),
                    kind: InvariantKind::Runtime,
                    status: SelfcheckStatus::Pass,
                }],
            })
        }
    }

    let mut commands = clocked();
    assert_eq!(commands.selfcheck(), Err(CommandError::UnknownCommand));
    commands
        .register(SELFCHECK_SPEC, Box::new(Report))
        .expect("registers");
    let report = commands.selfcheck().expect("a report");
    assert_eq!(report.slice, "S01");
    assert_eq!(report.rows.len(), 1);
    assert_eq!(report.rows[0].status, SelfcheckStatus::Pass);
    let spec = SELFCHECK_SPEC;
    assert_eq!(
        (spec.name, spec.pre_session, spec.feature_tag),
        (CommandName::Selfcheck, true, FeatureTag::OfflineOk)
    );
}

#[test]
fn command_names_are_the_closed_list_of_s09() {
    let names: Vec<&str> = CommandName::ALL.iter().map(|name| name.as_str()).collect();
    assert_eq!(
        names,
        [
            "selfcheck",
            "save_account",
            "list_accounts",
            "save_manual_journal_draft",
            "list_manual_journal_drafts",
            "post_manual_journal",
            "reverse_manual_journal",
            "trial_balance",
            "list_documents",
            "profit_and_loss",
            "balance_sheet",
            "drill_down",
            "create_vault",
            "open_vault",
            "close_vault",
            "backup_vault",
            "restore_vault",
            "accept_restore",
            "save_vault_setting",
            "save_contact",
            "list_contacts",
            "save_tax_code",
            "list_tax_codes",
            "record_fx_rate",
            "list_fx_rates",
            "post_fx_realisation",
            "post_revaluation",
            "enable_second_book",
            "second_books",
            "later_features",
            "declare_group_book",
            "group_status",
            "post_elimination",
            "save_document_draft",
            "preview_document",
            "post_document",
            "reverse_document",
            "list_open_items",
            "allocate",
            "unallocate",
            "aged_list",
            "import_bank_csv",
            "import_exchange_batch",
            "exchange_drafts",
            "take_exchange_drafts",
            "list_statement_lines",
            "code_statement_line",
            "find_candidates",
            "confirm_match",
            "unmatch",
            "save_reconciliation",
            "list_reconciliations",
            "finalise_reconciliation",
            "create_fiscal_year",
            "list_fiscal_years",
            "ledger_policy",
            "apply_ledger_policy",
            "set_lock_date",
            "build_year_end_close",
            "close_year",
            "reopen_year",
            "define_statutory_period",
            "list_statutory_periods",
            "transition_statutory_period",
            "define_management_slice",
            "list_management_slices",
            "reopen_reconciliation",
            "add_user",
            "list_users",
            "disable_user",
            "set_role",
            "change_passphrase",
            "remove_key_slot",
            "install_pack",
            "pin_pack_set",
            "drift_report",
            "list_packs",
            "rule_in_force",
            "list_rule_versions",
            "statutory_calendar",
            "check_party_identifier",
            "pack_info",
            "document_tax",
            "reproduce_document",
            "get_return_draft",
            "prepare_return",
            "write_vat_handoff",
            "check_vat_handoff",
            "list_registers",
            "accountant_checklist",
            "record_decision",
            "save_tracking",
            "list_tracking",
            "import_opening_balances",
            "list_vaults",
            "licence_status",
            "enter_licence",
            "attach_file",
            "open_attachment",
            "list_attachments",
            "check_attachments",
            "clean_unreferenced_blobs",
            "build_checklist",
            "close_month",
            "export_audit_trail",
            "list_queue",
            "view_proposal",
            "approve",
            "reject",
            "rebuild_rule_index",
            "propose_from_rules",
            "propose_from_matches",
            "list_match_proposals",
            "approve_match",
            "batch_approve",
            "reverse_batch",
            "set_air_gap",
            "air_gap_state",
            "add_destination",
            "allow_list",
            "classify_with_model",
            "compute_ratios",
            "activity_statistics",
            "rebuild_read_models",
            "compare_periods",
            "chart_series",
            "cash_flow_statement",
            "save_skill",
            "list_skills",
            "propose_from_skills",
            "save_recurring_journal",
            "list_recurring_journals",
            "run_recurring_journals",
            "list_audit_events",
            "save_budget",
            "budget_against_actual",
            "save_asset",
            "list_assets",
            "prepare_depreciation",
            "flux_review",
            "save_flux_explanation",
            "journal_audit",
            "review_audit_entry",
            "save_loss_rates",
            "expected_credit_loss",
            "prepare_credit_provision",
            "save_capital_project",
            "list_capital_projects",
            "save_driver",
            "save_forecast",
            "list_forecasts",
            "save_scenario",
            "list_scenarios",
            "compare_scenarios",
            "forecast_accuracy",
            "save_facility",
            "save_covenant",
            "treasury_position",
            "save_revenue_contract",
            "list_revenue_contracts",
            "prepare_recognition",
            "save_capital_structure",
            "capital_structure",
            "returns_and_eva",
            "save_tax_computation",
            "tax_computation",
            "prepare_tax_journal",
            "command_centre",
            "spend_review",
            "save_earnings_map",
            "earnings_quality",
            "board_pack",
            "save_board_commentary",
            "mark_board_pack_final",
            "save_valuation",
            "list_valuations",
            "valuation_range",
            "model_register",
            "review_model",
            "controls",
            "save_control",
            "record_control_test",
            "certify_controls",
            "unit_economics",
            "save_fair_value",
            "list_fair_values",
            "prepare_remeasurement",
            "save_distributable_map",
            "save_shareholder_return",
            "shareholder_returns",
            "prepare_dividend",
            "save_deal",
            "mergers",
            "save_rate_basis",
            "market_risk",
            "save_simulation",
            "list_simulations",
            "run_simulation",
            "pricing_margins",
            "revenue_bridge",
            "save_benchmark",
            "benchmarks",
            "transfer_pricing",
            "save_transfer_pricing_policy",
            "transfer_pricing_test",
            "client_status",
            "search_postings",
            "sealed_ledger",
            "export_sealed",
            "receive_sealed",
            "acknowledge_sealed",
            "consolidation",
            "export_entity_return",
            "import_entity_return",
            "save_consolidation",
            "exit_cash_scheme",
        ]
    );
    for name in CommandName::ALL {
        let json = serde_json::to_string(name).expect("serialises");
        assert_eq!(json, format!("\"{}\"", name.as_str()));
        let back: CommandName = serde_json::from_str(&json).expect("deserialises");
        assert_eq!(back, *name);
        assert_eq!(name.to_string(), name.as_str());
    }
    assert!(serde_json::from_str::<CommandName>("\"delete_document\"").is_err());
}

#[test]
fn no_command_edits_or_deletes_a_posted_document() {
    // INV-L03: the commands whose arguments take a posted document only
    // reverse it or read it.
    let users: Vec<(CommandName, PostedDocumentUse)> = CommandName::ALL
        .iter()
        .filter_map(|name| name.posted_document_use().map(|usage| (*name, usage)))
        .collect();
    assert_eq!(
        users,
        [
            (
                CommandName::ReverseManualJournal,
                PostedDocumentUse::Reverse
            ),
            (CommandName::DrillDown, PostedDocumentUse::Read),
            (CommandName::PostFxRealisation, PostedDocumentUse::Read),
            (CommandName::ReverseDocument, PostedDocumentUse::Reverse),
            (CommandName::Allocate, PostedDocumentUse::Read),
            (CommandName::ConfirmMatch, PostedDocumentUse::Read),
            (CommandName::AttachFile, PostedDocumentUse::Read),
            (CommandName::ListAttachments, PostedDocumentUse::Read),
            (CommandName::ExportSealed, PostedDocumentUse::Read),
        ]
    );
}

#[test]
fn the_ledger_commands_are_registered_once_as_offline_session_commands() {
    let mut commands = clocked();
    register_ledger_commands(&mut commands).expect("registers");
    // Every S01 command but selfcheck now has a handler and needs a session.
    for name in CommandName::ALL {
        // The pack commands that need no vault run before a session exists and
        // are tested in `s09_tests` (S09).
        if matches!(
            name,
            CommandName::InstallPack
                | CommandName::ListPacks
                | CommandName::PackInfo
                | CommandName::ListVaults
                // Registered by `aurion-l5-review` (S14, D-149), tested there.
                | CommandName::BuildChecklist
                | CommandName::CloseMonth
                | CommandName::ListQueue
                | CommandName::ViewProposal
                | CommandName::Approve
                | CommandName::Reject
                | CommandName::RebuildRuleIndex
                | CommandName::ProposeFromRules
                | CommandName::ProposeFromMatches
                | CommandName::ListMatchProposals
                | CommandName::ApproveMatch
                | CommandName::BatchApprove
                | CommandName::ReverseBatch
                | CommandName::ClassifyWithModel
                | CommandName::ComputeRatios
                | CommandName::ActivityStatistics
                | CommandName::RebuildReadModels
                | CommandName::ComparePeriods
                | CommandName::ChartSeries
                | CommandName::CashFlowStatement
                | CommandName::SaveSkill
                | CommandName::ListSkills
                | CommandName::ProposeFromSkills
                | CommandName::SaveRecurringJournal
                | CommandName::ListRecurringJournals
                | CommandName::RunRecurringJournals
                | CommandName::SaveBudget
                | CommandName::BudgetAgainstActual
                | CommandName::SaveAsset
                | CommandName::SaveCapitalProject
                | CommandName::ListCapitalProjects
                | CommandName::SaveDriver
                | CommandName::SaveForecast
                | CommandName::ListForecasts
                | CommandName::SaveScenario
                | CommandName::ListScenarios
                | CommandName::CompareScenarios
                | CommandName::ForecastAccuracy
                | CommandName::SaveFacility
                | CommandName::SaveCovenant
                | CommandName::TreasuryPosition
                | CommandName::CommandCentre
                | CommandName::SpendReview
                | CommandName::SaveEarningsMap
                | CommandName::EarningsQuality
                | CommandName::BoardPack
                | CommandName::SaveBoardCommentary
                | CommandName::MarkBoardPackFinal
                | CommandName::SaveValuation
                | CommandName::ListValuations
                | CommandName::ValuationRange
                | CommandName::UnitEconomics
                | CommandName::PricingMargins
                | CommandName::RevenueBridge
                | CommandName::SaveBenchmark
                | CommandName::Benchmarks
                | CommandName::TransferPricing
                | CommandName::SaveTransferPricingPolicy
                | CommandName::TransferPricingTest
                | CommandName::ClientStatus
                | CommandName::SearchPostings
                | CommandName::SealedLedger
                | CommandName::ExportSealed
                | CommandName::ReceiveSealed
                | CommandName::AcknowledgeSealed
                | CommandName::Consolidation
                | CommandName::ExportEntityReturn
                | CommandName::ImportEntityReturn
                | CommandName::SaveConsolidation
                | CommandName::ModelRegister
                | CommandName::ReviewModel
                | CommandName::Controls
                | CommandName::SaveControl
                | CommandName::RecordControlTest
                | CommandName::CertifyControls
                | CommandName::SaveLossRates
                | CommandName::ExpectedCreditLoss
                | CommandName::PrepareCreditProvision
                | CommandName::ListAssets
                | CommandName::PrepareDepreciation
                | CommandName::SaveRevenueContract
                | CommandName::ListRevenueContracts
                | CommandName::PrepareRecognition
                | CommandName::SaveFairValue
                | CommandName::ListFairValues
                | CommandName::PrepareRemeasurement
                | CommandName::SaveDistributableMap
                | CommandName::SaveShareholderReturn
                | CommandName::ShareholderReturns
                | CommandName::PrepareDividend
                | CommandName::SaveDeal
                | CommandName::Mergers
                | CommandName::SaveRateBasis
                | CommandName::MarketRisk
                | CommandName::SaveSimulation
                | CommandName::ListSimulations
                | CommandName::RunSimulation
                | CommandName::SaveCapitalStructure
                | CommandName::CapitalStructure
                | CommandName::ReturnsAndEva
                | CommandName::SaveTaxComputation
                | CommandName::TaxComputation
                | CommandName::PrepareTaxJournal
                | CommandName::FluxReview
                | CommandName::SaveFluxExplanation
                | CommandName::JournalAudit
                | CommandName::ReviewAuditEntry
        ) {
            continue;
        }
        let response = commands.dispatch(request(*name, None, json!({})));
        // The vault commands that run before a session exists read their
        // payload first: an empty one is not their argument struct.
        let expected = match name {
            CommandName::Selfcheck => "UnknownCommand",
            CommandName::CreateVault | CommandName::OpenVault | CommandName::RestoreVault => {
                "ShapeInvalid"
            }
            // The licence lives in the application data folder, which this host has none of.
            CommandName::LicenceStatus | CommandName::EnterLicence => "LicenceStoreFailed",
            _ => "NoSession",
        };
        assert_eq!(code(&response), expected, "{name}");
    }
    assert_eq!(
        register_ledger_commands(&mut commands),
        Err(CommandError::DuplicateCommand)
    );
}

/// Dispatches one ledger command in the composed session and reads its
/// result.
fn run<T: for<'de> serde::Deserialize<'de>>(
    commands: &mut Commands,
    view: &SessionView,
    command: CommandName,
    payload: Value,
) -> Result<T, String> {
    let response = commands.dispatch(request(command, Some(&view.session_id), payload));
    assert_eq!(response.events, Vec::new());
    match response.result {
        Ok(outcome) => Ok(outcome.read().expect("the result type")),
        Err(error) => Err(error.code().to_owned()),
    }
}

fn account(code: &str, name: &str, account_type: &str) -> Value {
    json!({"account": {"code": code, "name": name, "type": account_type, "active": true}})
}

fn line(account_id: &str, amount: &str) -> Value {
    json!({"account_id": account_id, "amount": {"text": amount, "currency": "GBP"}})
}

/// Cash is account 1, Capital 2, Rent 3.
fn three_accounts(commands: &mut Commands, view: &SessionView) {
    for (code, name, account_type) in [
        ("1010", "Cash", "asset"),
        ("3000", "Capital", "equity"),
        ("6000", "Rent", "expense"),
    ] {
        let receipt: MasterDataReceipt = run(
            commands,
            view,
            CommandName::SaveAccount,
            account(code, name, account_type),
        )
        .expect("saves");
        assert_eq!(receipt.version, 1);
    }
}

#[test]
fn accounts_are_saved_and_listed_through_dispatch() {
    let file = TestFile::new();
    let (mut commands, view) = composed(&file, "2030-01-01T09:00:00Z");
    three_accounts(&mut commands, &view);

    let accounts: Vec<Account> =
        run(&mut commands, &view, CommandName::ListAccounts, json!({})).expect("lists");
    assert_eq!(
        accounts
            .iter()
            .map(|account| (account.account_id.to_string(), account.code.clone()))
            .collect::<Vec<_>>(),
        [
            ("1".to_owned(), "1010".to_owned()),
            ("2".to_owned(), "3000".to_owned()),
            ("3".to_owned(), "6000".to_owned()),
        ]
    );
    let expenses: Vec<Account> = run(
        &mut commands,
        &view,
        CommandName::ListAccounts,
        json!({"filter": {"type": "expense"}}),
    )
    .expect("lists");
    assert_eq!(expenses.len(), 1);

    // A rename is version 2, and its audit row carries the clock's time.
    let renamed: MasterDataReceipt = run(
        &mut commands,
        &view,
        CommandName::SaveAccount,
        json!({"account": {"account_id": "3", "code": "6000", "name": "Rent and rates",
               "type": "expense", "active": true}}),
    )
    .expect("saves");
    assert_eq!(renamed.version, 2);
    assert_eq!(renamed.object_ref, "account:3");
    let session = commands.session_mut(&view.session_id).expect("the session");
    let events = list_events(session.connection(), &AuditFilter::default()).expect("lists");
    assert_eq!(events.len(), 4);
    for event in &events {
        assert_eq!(event.utc.to_string(), "2030-01-01T09:00:00Z");
        assert_eq!(event.action.as_str(), "MASTER_DATA_CHANGED");
    }

    // A kernel refusal comes back as its code.
    let taken: Result<MasterDataReceipt, String> = run(
        &mut commands,
        &view,
        CommandName::SaveAccount,
        account("1010", "Petty cash", "asset"),
    );
    assert_eq!(taken, Err("CodeTaken".to_owned()));
}

#[test]
fn a_journal_is_drafted_posted_reversed_and_read_through_dispatch() {
    let file = TestFile::new();
    let (mut commands, view) = composed(&file, "2030-01-05T09:00:00Z");
    three_accounts(&mut commands, &view);

    // The arguments name no book: the handler takes it from the session.
    let draft_id: String = run(
        &mut commands,
        &view,
        CommandName::SaveManualJournalDraft,
        json!({"date": "2030-01-05", "adjustment": false, "narrative": "J1",
               "lines": [line("1", "5000.00"), line("2", "-4000.00")]}),
    )
    .expect("saves a draft that does not balance yet");
    assert_eq!(draft_id, "1");

    let unbalanced: Result<CommitReceipt, String> = run(
        &mut commands,
        &view,
        CommandName::PostManualJournal,
        json!({"draft_id": "1", "idempotency_key": "form-1"}),
    );
    assert_eq!(unbalanced, Err("Unbalanced".to_owned()));

    let same_id: String = run(
        &mut commands,
        &view,
        CommandName::SaveManualJournalDraft,
        json!({"draft_id": "1", "date": "2030-01-05", "adjustment": false, "narrative": "J1",
               "lines": [line("1", "5000.00"), line("2", "-5000.00")]}),
    )
    .expect("updates the draft");
    assert_eq!(same_id, "1");
    let drafts: Vec<ManualJournalDraftView> = run(
        &mut commands,
        &view,
        CommandName::ListManualJournalDrafts,
        json!({}),
    )
    .expect("lists");
    assert_eq!(drafts.len(), 1);
    assert_eq!(drafts[0].input.book_id, view.book_id);
    assert_eq!(drafts[0].input.narrative, "J1");

    let posted: CommitReceipt = run(
        &mut commands,
        &view,
        CommandName::PostManualJournal,
        json!({"draft_id": "1", "idempotency_key": "form-1"}),
    )
    .expect("posts");
    assert_eq!(
        (posted.journal_code.as_str(), posted.number, posted.replayed),
        ("GJ", 1, false)
    );
    let again: CommitReceipt = run(
        &mut commands,
        &view,
        CommandName::PostManualJournal,
        json!({"draft_id": "1", "idempotency_key": "form-1"}),
    )
    .expect("the same form sent again");
    assert!(again.replayed);
    assert_eq!(again.document_id, posted.document_id);

    let not_a_draft: Result<String, String> = run(
        &mut commands,
        &view,
        CommandName::SaveManualJournalDraft,
        json!({"draft_id": "1", "date": "2030-01-05", "adjustment": false, "narrative": "x",
               "lines": []}),
    );
    assert_eq!(not_a_draft, Err("NotADraft".to_owned()));
    let drafts: Vec<ManualJournalDraftView> = run(
        &mut commands,
        &view,
        CommandName::ListManualJournalDrafts,
        json!({}),
    )
    .expect("lists");
    assert_eq!(drafts, Vec::new());

    let range = json!({"selector": {"range": {"start": "2030-01-01", "end": "2030-01-31"}}});
    let balance: TrialBalance = run(
        &mut commands,
        &view,
        CommandName::TrialBalance,
        range.clone(),
    )
    .expect("a trial balance");
    assert_eq!(balance.book_id, view.book_id);
    assert_eq!(
        balance
            .rows
            .iter()
            .map(|row| row.balance.minor)
            .collect::<Vec<_>>(),
        [500_000, -500_000]
    );
    assert_eq!(balance.total.minor, 0);

    let reversal: CommitReceipt = run(
        &mut commands,
        &view,
        CommandName::ReverseManualJournal,
        json!({"document_id": posted.document_id.to_string(), "date": "2030-01-06",
               "idempotency_key": "reverse-1"}),
    )
    .expect("reverses");
    assert_eq!(reversal.number, 2);
    let twice: Result<CommitReceipt, String> = run(
        &mut commands,
        &view,
        CommandName::ReverseManualJournal,
        json!({"document_id": posted.document_id.to_string(), "idempotency_key": "reverse-2"}),
    );
    assert_eq!(twice, Err("AlreadyReversed".to_owned()));

    let documents: Vec<DocumentView> =
        run(&mut commands, &view, CommandName::ListDocuments, json!({})).expect("lists");
    assert_eq!(documents.len(), 2);
    assert_eq!(documents[0].reversed_by, Some(reversal.document_id));
    assert_eq!(
        documents[1].intent.header.dates.date.to_string(),
        "2030-01-06"
    );
    assert_eq!(
        documents[0].provenance.approved_at.to_string(),
        "2030-01-05T09:00:00Z",
        "the approval time is the clock's time"
    );
    assert_eq!(documents[0].provenance.approved_by, view.user_id);
    let in_range: Vec<DocumentView> = run(
        &mut commands,
        &view,
        CommandName::ListDocuments,
        json!({"range": {"start": "2030-01-06", "end": "2030-01-06"}, "journal_code": "GJ",
               "document_type": "manual_journal"}),
    )
    .expect("lists");
    assert_eq!(in_range.len(), 1);

    let balance: TrialBalance =
        run(&mut commands, &view, CommandName::TrialBalance, range).expect("a trial balance");
    assert_eq!(
        balance
            .rows
            .iter()
            .map(|row| row.balance.minor)
            .collect::<Vec<_>>(),
        [0, 0]
    );

    let session = commands.session_mut(&view.session_id).expect("the session");
    assert!(
        verify_chain(session.connection(), &AuditRange::ALL)
            .expect("verifies")
            .ok
    );
}

#[test]
fn a_payload_that_is_not_the_argument_struct_is_refused_and_writes_nothing() {
    let file = TestFile::new();
    let (mut commands, view) = composed(&file, "2030-01-05T09:00:00Z");
    three_accounts(&mut commands, &view);

    let cases: Vec<(CommandName, Value)> = vec![
        (CommandName::SaveAccount, json!({})),
        (
            CommandName::SaveAccount,
            json!({"account": {"code": "1", "name": "x", "type": "asset", "active": true,
                   "balance": "5"}}),
        ),
        (
            CommandName::SaveAccount,
            json!({"account": {"code": "1", "name": "x", "type": "bank", "active": true}}),
        ),
        (
            CommandName::PostManualJournal,
            json!({"draft_id": 1, "idempotency_key": "k"}),
        ),
        (
            CommandName::PostManualJournal,
            json!({"draft_id": "1", "idempotency_key": ""}),
        ),
        (
            CommandName::ReverseManualJournal,
            json!({"document_id": "one", "idempotency_key": "k"}),
        ),
        (
            CommandName::TrialBalance,
            json!({"selector": {"range": {"start": "2030-1-1", "end": "2030-01-31"}}}),
        ),
        (
            CommandName::SaveManualJournalDraft,
            json!({"date": "2030-01-05", "adjustment": false, "narrative": "x",
                   "lines": [{"account_id": "1", "amount": 5000}]}),
        ),
        (
            CommandName::SaveManualJournalDraft,
            json!({"book_id": "1", "date": "2030-01-05", "adjustment": false,
                   "narrative": "x", "lines": []}),
        ),
        (
            CommandName::ListManualJournalDrafts,
            json!({"book_id": "1"}),
        ),
    ];
    for (command, payload) in cases {
        let response = commands.dispatch(request(command, Some(&view.session_id), payload.clone()));
        assert_eq!(code(&response), "ShapeInvalid", "{command} {payload}");
    }
    let session = commands.session_mut(&view.session_id).expect("the session");
    let events = list_events(session.connection(), &AuditFilter::default()).expect("lists");
    assert_eq!(events.len(), 3, "only the three account saves wrote a row");
}

#[test]
fn error_codes_are_the_names_of_the_blueprint() {
    for (error, name) in [
        (CommandError::UnknownCommand, "UnknownCommand"),
        (CommandError::DuplicateCommand, "DuplicateCommand"),
        (CommandError::NoSession, "NoSession"),
        (CommandError::FeatureNeedsNetwork, "FeatureNeedsNetwork"),
        (CommandError::RedLine, "RedLine"),
        (CommandError::UserDisabled, "UserDisabled"),
        (CommandError::ClockNotSet, "ClockNotSet"),
        (CommandError::ShapeInvalid, "ShapeInvalid"),
        (
            CommandError::Ledger(aurion_l1_ledger::LedgerError::Unbalanced),
            "Unbalanced",
        ),
        (CommandError::Other("Custom".to_owned()), "Custom"),
    ] {
        assert_eq!(error.code(), name);
        assert_eq!(error.to_string(), name);
    }
}
