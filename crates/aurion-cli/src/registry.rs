//! The invariant registry: every invariant of 07_INVARIANTS.md with its id,
//! name, first slice and kind, in the order of `invariant_ids.txt`.

use crate::channel::InvariantKind;

/// One row of the registry. It is the registry row type, not a channel
/// type; the report row adds a status to it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvariantRow {
    /// The invariant id, `INV-xnn`.
    pub id: &'static str,
    /// The invariant name.
    pub name: &'static str,
    /// The first slice, `Snn`, or the gate of a later invariant.
    pub first: &'static str,
    /// Where selfcheck takes the result from (D-145).
    pub kind: InvariantKind,
}

/// The ids of 07_INVARIANTS.md sections 4, 4a and 5 to 10, one per line, in
/// file order. The registry is checked against this list (INV-A03).
pub const INVARIANT_IDS: &str = include_str!("../invariant_ids.txt");

/// The gates that later invariants hold in place of a slice.
pub const GATES: [&str; 3] = ["multi-currency gate", "unified gate", "multi-book gate"];

/// A row whose check function selfcheck runs.
const fn runtime(id: &'static str, name: &'static str, first: &'static str) -> InvariantRow {
    InvariantRow {
        id,
        name,
        first,
        kind: InvariantKind::Runtime,
    }
}

/// A row whose result selfcheck reads from the report of
/// `cargo xtask check-all`.
const fn from_report(id: &'static str, name: &'static str, first: &'static str) -> InvariantRow {
    InvariantRow {
        id,
        name,
        first,
        kind: InvariantKind::Static,
    }
}

/// The registry.
pub const REGISTRY: &[InvariantRow] = &[
    // Section 4: slice 0.
    from_report("INV-M01", "money_has_no_float_path", "S00"),
    runtime("INV-M02", "money_add_requires_same_currency", "S00"),
    runtime("INV-M03", "minor_units_follow_iso4217", "S00"),
    runtime("INV-M04", "rounding_mode_is_explicit", "S00"),
    runtime("INV-M05", "allocation_parts_sum_to_total", "S00"),
    runtime("INV-M06", "overflow_is_error_not_wrap", "S00"),
    from_report("INV-A01", "layers_point_downward", "S00"),
    from_report("INV-A02", "no_network_dependency_outside_egress", "S00"),
    runtime("INV-A03", "harness_lists_every_invariant", "S00"),
    from_report("INV-A04", "ui_has_no_money_arithmetic", "S00"),
    // Section 4a: architecture after slice 0.
    runtime("INV-A05", "layer_writes_only_its_own_tables", "S04"),
    // Section 5: ledger.
    runtime("INV-L01", "debits_equal_credits_on_every_commit", "S01"),
    runtime("INV-L02", "trial_balance_is_zero", "S01"),
    runtime(
        "INV-L03",
        "posted_document_cannot_be_updated_or_deleted",
        "S01",
    ),
    runtime("INV-L04", "reversal_restores_position", "S01"),
    runtime(
        "INV-L05",
        "audit_chain_is_unbroken_and_every_commit_writes_a_row",
        "S01",
    ),
    runtime(
        "INV-L06",
        "assets_equal_liabilities_plus_equity_including_current_earnings",
        "S02",
    ),
    runtime(
        "INV-L07",
        "assets_equal_liabilities_plus_equity_after_close",
        "S08",
    ),
    runtime("INV-L08", "report_totals_equal_trial_balance", "S02"),
    runtime("INV-L09", "document_numbers_are_gapless", "S04"),
    runtime("INV-L10", "lock_date_rejects_post", "S08"),
    runtime(
        "INV-L11",
        "management_slice_never_feeds_statutory_report",
        "S08",
    ),
    runtime("INV-L12", "closed_year_reopens_only_by_reversal", "S08"),
    runtime("INV-L13", "only_human_actor_can_commit", "S01"),
    runtime("INV-L14", "commit_is_idempotent", "S01"),
    runtime("INV-L15", "ledger_policy_is_enforced", "S08"),
    runtime(
        "INV-L16",
        "master_data_change_writes_version_and_audit",
        "S01",
    ),
    runtime("INV-L17", "unit_of_work_is_all_or_nothing", "S04"),
    // Section 6: vault.
    runtime("INV-V01", "backup_damage_restore_balances_match", "S03"),
    runtime("INV-V02", "wrong_key_fails_closed", "S03"),
    runtime("INV-V03", "second_writer_is_refused", "S03"),
    runtime(
        "INV-V04",
        "crash_mid_commit_leaves_consistent_ledger",
        "S03",
    ),
    runtime("INV-V05", "deleting_cache_changes_no_posting", "S03"),
    runtime("INV-V06", "sync_folder_open_is_refused", "S03"),
    runtime("INV-V07", "schema_migrations_are_frozen", "S03"),
    // Section 7: subledger.
    runtime(
        "INV-S01",
        "tax_inclusive_and_exclusive_match_in_minor_units",
        "S04",
    ),
    runtime("INV-S02", "ar_control_equals_open_items", "S04"),
    runtime("INV-S03", "ap_control_equals_open_items", "S05"),
    runtime("INV-S04", "allocation_never_exceeds_open_amount", "S06"),
    runtime("INV-S05", "unallocation_restores_open_items", "S06"),
    runtime("INV-S06", "aged_lists_sum_to_control", "S06"),
    runtime("INV-S07", "bank_import_is_idempotent", "S07"),
    runtime("INV-S08", "reconciliation_equation_holds", "S07"),
    runtime("INV-S09", "statement_lines_are_immutable", "S07"),
    runtime("INV-S10", "control_accounts_reject_manual_journals", "S04"),
    runtime(
        "INV-S11",
        "payment_basis_release_is_exact_and_reversible",
        "S11",
    ),
    // Section 8: cartridge.
    runtime("INV-C01", "backdate_uses_old_rule_version", "S09"),
    runtime("INV-C02", "unsigned_or_tampered_pack_is_refused", "S09"),
    runtime("INV-C03", "pack_update_mutates_no_posting", "S09"),
    runtime("INV-C04", "stored_rule_version_reproduces_amounts", "S10"),
    from_report("INV-C05", "released_rule_modules_are_frozen", "S09"),
    runtime("INV-C06", "second_cartridge_does_not_move_balances", "S17"),
    runtime(
        "INV-C07",
        "single_country_setup_loads_no_unified_accounts",
        "S09",
    ),
    runtime("INV-C08", "no_rule_in_force_fails_closed", "S09"),
    from_report("INV-C09", "cartridge_crates_have_no_io", "S09"),
    runtime("INV-C10", "golden_tests_cite_a_research_source", "S14"),
    from_report("INV-C11", "kernel_names_no_jurisdiction", "S09"),
    runtime(
        "INV-C12",
        "reference_date_override_is_human_only_and_audited",
        "S10",
    ),
    // Section 9: review.
    runtime("INV-R01", "approval_writes_provenance", "S36"),
    runtime("INV-R02", "edit_writes_learning_record_not_posting", "S36"),
    runtime(
        "INV-R03",
        "proposal_has_no_amount_or_confidence_field",
        "S36",
    ),
    runtime(
        "INV-R04",
        "blue_needs_rule_history_and_clear_guardrail",
        "S37",
    ),
    runtime("INV-R05", "gold_has_no_writer", "S36"),
    runtime("INV-R06", "proposer_cannot_post", "S36"),
    runtime("INV-R07", "air_gap_fails_closed", "S38"),
    runtime("INV-R08", "redaction_blocks_forbidden_fields", "S38"),
    runtime(
        "INV-R09",
        "model_output_outside_closed_set_is_rejected",
        "S39",
    ),
    runtime(
        "INV-R10",
        "rebuilding_read_models_changes_no_posting",
        "S40",
    ),
    runtime("INV-R11", "ratio_refuses_without_required_classes", "S40"),
    from_report(
        "INV-R12",
        "redacted_payload_has_one_construction_site",
        "S38",
    ),
    runtime("INV-R13", "egress_refuses_unlisted_destination", "S38"),
    runtime("INV-R14", "chart_values_equal_statement_cells", "S41"),
    // Section 10: later; these hold a gate in place of a slice.
    runtime(
        "INV-X01",
        "fx_invoice_at_rate_a_settled_at_rate_b_posts_realised_difference_and_books_balance",
        "multi-currency gate",
    ),
    runtime(
        "INV-X02",
        "unified_overlay_writes_no_elimination_in_statutory_book",
        "unified gate",
    ),
    runtime(
        "INV-X03",
        "second_book_is_second_pipeline_not_copy",
        "multi-book gate",
    ),
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::harness::Slice;

    #[test]
    fn the_registry_lists_the_75_invariants_in_file_order() {
        let ids: Vec<&str> = INVARIANT_IDS.lines().collect();
        assert_eq!(ids.len(), 75);
        let listed: Vec<&str> = REGISTRY.iter().map(|row| row.id).collect();
        assert_eq!(listed, ids);
    }

    #[test]
    fn exactly_the_eight_rows_of_d145_are_static() {
        let from_the_report: Vec<&str> = REGISTRY
            .iter()
            .filter(|row| row.kind == InvariantKind::Static)
            .map(|row| row.id)
            .collect();
        assert_eq!(
            from_the_report,
            [
                "INV-M01", "INV-A01", "INV-A02", "INV-A04", "INV-C05", "INV-C09", "INV-C11",
                "INV-R12"
            ]
        );
    }

    #[test]
    fn every_row_is_well_formed() {
        for row in REGISTRY {
            let id = row.id.as_bytes();
            assert!(
                id.len() == 7
                    && row.id.starts_with("INV-")
                    && id[4].is_ascii_uppercase()
                    && id[5].is_ascii_digit()
                    && id[6].is_ascii_digit(),
                "id {}",
                row.id
            );
            assert!(
                !row.name.is_empty()
                    && row.name.bytes().all(|byte| byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || byte == b'_'),
                "name of {}",
                row.id
            );
            assert!(
                Slice::parse(row.first).is_some() || GATES.contains(&row.first),
                "first slice of {}: {}",
                row.id,
                row.first
            );
        }
    }

    #[test]
    fn slice_0_holds_exactly_the_ten_rows_of_section_4() {
        let slice_0: Vec<&str> = REGISTRY
            .iter()
            .filter(|row| row.first == "S00")
            .map(|row| row.id)
            .collect();
        assert_eq!(
            slice_0,
            [
                "INV-M01", "INV-M02", "INV-M03", "INV-M04", "INV-M05", "INV-M06", "INV-A01",
                "INV-A02", "INV-A03", "INV-A04"
            ]
        );
    }

    #[test]
    fn rows_carry_the_names_and_first_slices_of_the_invariants_file() {
        let row = |id: &str| {
            REGISTRY
                .iter()
                .find(|row| row.id == id)
                .unwrap_or_else(|| panic!("{id} is in the registry"))
        };
        assert_eq!(row("INV-M01").name, "money_has_no_float_path");
        assert_eq!(row("INV-A03").name, "harness_lists_every_invariant");
        assert_eq!(row("INV-A05").first, "S04");
        assert_eq!(row("INV-L07").first, "S08");
        assert_eq!(row("INV-S11").first, "S11");
        assert_eq!(row("INV-C06").first, "S17");
        assert_eq!(row("INV-R14").name, "chart_values_equal_statement_cells");
        assert_eq!(row("INV-R14").first, "S41");
        assert_eq!(row("INV-X01").first, "multi-currency gate");
        assert_eq!(row("INV-X02").first, "unified gate");
        assert_eq!(row("INV-X03").first, "multi-book gate");
    }
}
