//! The binding table and the structure of the harness (INV-A03).
//!
//! The harness is three tables: the registry, the binding table, which
//! maps each runtime invariant to one check function, and the id list
//! copied from 07_INVARIANTS.md. `structure_faults` checks that they agree.

use std::collections::BTreeSet;
use std::fmt;

use aurion_money::invariant_checks;

use aurion_l4_practice::commands::{InvariantKind, InvariantRow};

use crate::registry::{INVARIANT_IDS, REGISTRY};

/// Whether a row first due at `first` is due when the build is at `slice`. The slices S15 to S35
/// (the other countries' cartridges) are not built: the owner chose the United Kingdom cartridge
/// only (2026-12-07), so a row first due in one of them stays pending until its cartridge exists.
#[must_use]
pub fn is_due(first: &str, slice: Slice) -> bool {
    let Some(first) = Slice::parse(first) else {
        return APPROVED_GATES
            .iter()
            .any(|(gate, built)| *gate == first && *built <= slice);
    };
    let skipped = first >= Slice(15) && first <= Slice(35);
    first <= slice && !skipped
}

/// The later-horizon gates the owner has approved (G04), each with the slice its code
/// was built on: its rows are due from that slice, like a slice's own rows.
/// Multi-currency, unified and multi-book: approved 25 December 2026, built on S41.
pub const APPROVED_GATES: &[(&str, Slice)] =
    &[("multi-currency gate", Slice(41)), ("unified gate", Slice(41)), ("multi-book gate", Slice(41))];

/// A slice id, `S00` to `S99`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Slice(u8);

impl Slice {
    /// Reads `Snn`. Anything else, a gate name included, is not a slice.
    pub fn parse(text: &str) -> Option<Slice> {
        let digits = text.strip_prefix('S')?;
        if digits.len() != 2 || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return None;
        }
        digits.parse().ok().map(Slice)
    }
}

impl fmt::Display for Slice {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "S{:02}", self.0)
    }
}

/// A check function: `Ok`, or the cause of the failure. It is given the
/// slice the harness is run for, because a case marked "From Snn" inside a
/// row runs only from that slice (07_INVARIANTS.md section 2).
///
/// A check that panics is a FAIL with the panic text as its cause. That
/// holds for the thread the check runs on: a check that starts threads
/// joins them and reports their failure through its own result.
pub type CheckFn = fn(Slice) -> Result<(), String>;

/// One entry of the binding table: a registered test.
#[derive(Debug, Clone, Copy)]
pub struct Binding {
    /// The id of a runtime invariant.
    pub id: &'static str,
    /// The check function selfcheck runs for it.
    pub check: CheckFn,
}

/// The bindings of slice 0. INV-M02 to INV-M06 are the plain public
/// functions of `aurion_money::invariant_checks`; their cases are the same
/// at every slice.
const SLICE_0_BINDINGS: &[Binding] = &[
    Binding {
        id: "INV-M02",
        check: |_| invariant_checks::inv_m02(),
    },
    Binding {
        id: "INV-M03",
        check: |_| invariant_checks::inv_m03(),
    },
    Binding {
        id: "INV-M04",
        check: |_| invariant_checks::inv_m04(),
    },
    Binding {
        id: "INV-M05",
        check: |_| invariant_checks::inv_m05(),
    },
    Binding {
        id: "INV-M06",
        check: |_| invariant_checks::inv_m06(),
    },
    Binding {
        id: "INV-A03",
        check: inv_a03,
    },
];

/// The ledger rows of S01. They need the fault points and the digest of
/// the kernel's `test-fixtures` feature; a build without it leaves them
/// unbound, so a due one fails as unbound.
#[cfg(feature = "test-fixtures")]
const LEDGER_AND_VAULT: [Binding;
    crate::ledger_checks::BINDINGS.len() + crate::vault_checks::BINDINGS.len()] = joined(
    crate::ledger_checks::BINDINGS,
    crate::vault_checks::BINDINGS,
);
#[cfg(feature = "test-fixtures")]
const LEDGER_VAULT_SALES: [Binding; LEDGER_AND_VAULT.len() + crate::sales_checks::BINDINGS.len()] =
    joined(&LEDGER_AND_VAULT, crate::sales_checks::BINDINGS);
#[cfg(feature = "test-fixtures")]
const LEDGER_PERIOD: [Binding; LEDGER_VAULT_SALES.len() + crate::period_checks::BINDINGS.len()] =
    joined(&LEDGER_VAULT_SALES, crate::period_checks::BINDINGS);
#[cfg(feature = "test-fixtures")]
const LEDGER_ALL: [Binding; LEDGER_PERIOD.len() + crate::pack_checks::BINDINGS.len()] =
    joined(&LEDGER_PERIOD, crate::pack_checks::BINDINGS);
#[cfg(feature = "test-fixtures")]
const LEDGER_S11: [Binding; LEDGER_ALL.len() + crate::release_checks::BINDINGS.len()] =
    joined(&LEDGER_ALL, crate::release_checks::BINDINGS);
#[cfg(feature = "test-fixtures")]
const LEDGER_S36: [Binding; LEDGER_S11.len() + crate::s36_checks::BINDINGS.len()] =
    joined(&LEDGER_S11, crate::s36_checks::BINDINGS);
#[cfg(feature = "test-fixtures")]
const LEDGER_S37: [Binding; LEDGER_S36.len() + crate::s37_checks::BINDINGS.len()] =
    joined(&LEDGER_S36, crate::s37_checks::BINDINGS);
#[cfg(feature = "test-fixtures")]
const LEDGER_S38: [Binding; LEDGER_S37.len() + crate::s38_checks::BINDINGS.len()] =
    joined(&LEDGER_S37, crate::s38_checks::BINDINGS);
#[cfg(feature = "test-fixtures")]
const LEDGER_S39: [Binding; LEDGER_S38.len() + crate::s39_checks::BINDINGS.len()] =
    joined(&LEDGER_S38, crate::s39_checks::BINDINGS);
#[cfg(feature = "test-fixtures")]
const LEDGER_S40: [Binding; LEDGER_S39.len() + crate::s40_checks::BINDINGS.len()] =
    joined(&LEDGER_S39, crate::s40_checks::BINDINGS);
#[cfg(feature = "test-fixtures")]
const LEDGER_S41: [Binding; LEDGER_S40.len() + crate::s41_checks::BINDINGS.len()] =
    joined(&LEDGER_S40, crate::s41_checks::BINDINGS);
#[cfg(feature = "test-fixtures")]
const LEDGER_GATES: [Binding; LEDGER_S41.len() + crate::x_checks::BINDINGS.len()] =
    joined(&LEDGER_S41, crate::x_checks::BINDINGS);
#[cfg(feature = "test-fixtures")]
const LEDGER_BINDINGS: &[Binding] = &LEDGER_GATES;
#[cfg(not(feature = "test-fixtures"))]
const LEDGER_BINDINGS: &[Binding] = &[];

/// `first` followed by `second`. `first` is not empty.
const fn joined<const N: usize>(first: &[Binding], second: &[Binding]) -> [Binding; N] {
    let mut table = [first[0]; N];
    let mut index = 0;
    while index < first.len() {
        table[index] = first[index];
        index += 1;
    }
    let mut index = 0;
    while index < second.len() {
        table[first.len() + index] = second[index];
        index += 1;
    }
    table
}

const ALL_BINDINGS: [Binding; SLICE_0_BINDINGS.len() + LEDGER_BINDINGS.len()] =
    joined(SLICE_0_BINDINGS, LEDGER_BINDINGS);

/// The binding table: each runtime invariant that has a test, with its
/// check function.
pub const BINDINGS: &[Binding] = &ALL_BINDINGS;

/// A runtime row with an `xtask` case: the row also needs the entry that
/// `cargo xtask check-all` writes under its id (07 section 2, D-145).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct XtaskCase {
    /// The invariant id.
    pub id: &'static str,
    /// The slice from which the case counts.
    pub from: &'static str,
}

/// The runtime rows with an `xtask` case.
pub const XTASK_CASES: &[XtaskCase] = &[
    XtaskCase {
        id: "INV-L13",
        from: "S01",
    },
    XtaskCase {
        id: "INV-V07",
        from: "S03",
    },
    XtaskCase {
        id: "INV-C02",
        from: "S09",
    },
];

/// Whether the row `id` needs its report entry in a run for `slice`.
pub fn xtask_case_counts(id: &str, slice: Slice) -> bool {
    XTASK_CASES
        .iter()
        .any(|case| case.id == id && Slice::parse(case.from).is_some_and(|from| from <= slice))
}

/// The three tables of a harness.
#[derive(Debug, Clone, Copy)]
pub struct Tables {
    /// The registry rows.
    pub registry: &'static [InvariantRow],
    /// The binding table.
    pub bindings: &'static [Binding],
    /// The id list, one id per line.
    pub ids: &'static str,
}

/// The tables of the tree.
pub const TABLES: Tables = Tables {
    registry: REGISTRY,
    bindings: BINDINGS,
    ids: INVARIANT_IDS,
};

/// Fixture of INV-A03: one registry row removed, the last. Test data; never
/// used for the tree's own report.
pub const FIXTURE_ROW_REMOVED: Tables = Tables {
    registry: REGISTRY.split_at(REGISTRY.len() - 1).0,
    // The removed row's binding goes with it, so the only fault is the missing row.
    bindings: if same(BINDINGS[BINDINGS.len() - 1].id, REGISTRY[REGISTRY.len() - 1].id) {
        BINDINGS.split_at(BINDINGS.len() - 1).0
    } else {
        BINDINGS
    },
    ..TABLES
};

const fn same(left: &str, right: &str) -> bool {
    let (left, right) = (left.as_bytes(), right.as_bytes());
    if left.len() != right.len() {
        return false;
    }
    let mut index = 0;
    while index < left.len() {
        if left[index] != right[index] {
            return false;
        }
        index += 1;
    }
    true
}

/// Fixture of INV-A03: one due row with no binding entry, INV-M02. Test
/// data.
pub const FIXTURE_DUE_ROW_UNBOUND: Tables = Tables {
    bindings: BINDINGS.split_at(1).1,
    ..TABLES
};

/// The id that the fixture below binds and no registry row has.
const STRANGER: &str = "INV-Z99";

/// The binding table with one more entry, for `STRANGER`.
const BINDINGS_AND_STRANGER: [Binding; BINDINGS.len() + 1] = {
    let stranger = Binding {
        id: STRANGER,
        check: |_| Ok(()),
    };
    let mut table = [stranger; BINDINGS.len() + 1];
    let mut index = 0;
    while index < BINDINGS.len() {
        table[index] = BINDINGS[index];
        index += 1;
    }
    table
};

/// Fixture of INV-A03: one binding entry that names an invariant id with no
/// registry row. Test data.
pub const FIXTURE_BINDING_WITHOUT_ROW: Tables = Tables {
    bindings: &BINDINGS_AND_STRANGER,
    ..TABLES
};

/// The faults in the structure of a harness run for `slice`: registry ids
/// that repeat or differ from the id list in content or order, a binding
/// with no runtime registry row, and a due runtime row with no binding.
pub fn structure_faults(tables: &Tables, slice: Slice) -> Vec<String> {
    let mut faults = Vec::new();

    let mut registered = BTreeSet::new();
    for row in tables.registry {
        if !registered.insert(row.id) {
            faults.push(format!("{} is in the registry more than once", row.id));
        }
    }

    // The registry follows the id list in content and in order. Only the
    // first difference is reported: every later position follows from it.
    let listed: Vec<&str> = tables.ids.lines().collect();
    let in_registry: Vec<&str> = tables.registry.iter().map(|row| row.id).collect();
    let first_difference = (0..listed.len().max(in_registry.len()))
        .find(|position| listed.get(*position) != in_registry.get(*position));
    if let Some(position) = first_difference {
        let describe = |id: Option<&&str>| match id {
            Some(id) => format!("has {id}"),
            None => "ends".to_owned(),
        };
        faults.push(format!(
            "position {}: the id list {} and the registry {}",
            position + 1,
            describe(listed.get(position)),
            describe(in_registry.get(position)),
        ));
    }

    let mut bound = BTreeSet::new();
    for binding in tables.bindings {
        if !bound.insert(binding.id) {
            faults.push(format!("{} is bound more than once", binding.id));
            continue;
        }
        match tables.registry.iter().find(|row| row.id == binding.id) {
            None => faults.push(format!(
                "{} is bound to a check and has no registry row",
                binding.id
            )),
            Some(row) if row.kind == InvariantKind::Static => faults.push(format!(
                "{} is bound to a check and is a static row",
                binding.id
            )),
            Some(_) => {}
        }
    }

    for row in tables.registry {
        let due = is_due(row.first, slice);
        if due && row.kind == InvariantKind::Runtime && !bound.contains(row.id) {
            faults.push(format!(
                "{} is due at {} and has no check bound",
                row.id, row.first
            ));
        }
    }
    faults
}

/// INV-A03 harness_lists_every_invariant: the tables of the tree have no
/// structure fault for the slice the harness is run for, and each fixture
/// table has the fault it was written for.
pub fn inv_a03(slice: Slice) -> Result<(), String> {
    // Every case is run and reported: the tree, then each fixture.
    let mut cases: Vec<String> = structure_faults(&TABLES, slice)
        .into_iter()
        .map(|fault| format!("tree: {fault}"))
        .collect();
    let fixtures = [
        ("one registry row removed", FIXTURE_ROW_REMOVED, "INV-X03"),
        (
            "one due row with no binding entry",
            FIXTURE_DUE_ROW_UNBOUND,
            "INV-M02",
        ),
        (
            "one binding entry with no registry row",
            FIXTURE_BINDING_WITHOUT_ROW,
            STRANGER,
        ),
    ];
    for (name, fixture, expected) in fixtures {
        let faults = structure_faults(&fixture, slice);
        if !faults.iter().any(|fault| fault.contains(expected)) {
            cases.push(format!(
                "fixture \"{name}\" does not fail as intended: {faults:?}"
            ));
        }
    }
    if cases.is_empty() {
        Ok(())
    } else {
        Err(cases.join("; "))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const S00: Slice = Slice(0);

    fn passes(_slice: Slice) -> Result<(), String> {
        Ok(())
    }

    const fn row(id: &'static str, first: &'static str, kind: InvariantKind) -> InvariantRow {
        InvariantRow {
            id,
            name: "a_test_row",
            first,
            kind,
        }
    }

    const SMALL_REGISTRY: &[InvariantRow] = &[
        row("INV-T01", "S00", InvariantKind::Static),
        row("INV-T02", "S00", InvariantKind::Runtime),
        row("INV-T03", "S01", InvariantKind::Runtime),
        row("INV-T04", "unified gate", InvariantKind::Runtime),
    ];
    const SMALL_BINDINGS: &[Binding] = &[Binding {
        id: "INV-T02",
        check: passes,
    }];
    const SMALL_IDS: &str = "INV-T01\nINV-T02\nINV-T03\nINV-T04\n";
    const SMALL: Tables = Tables {
        registry: SMALL_REGISTRY,
        bindings: SMALL_BINDINGS,
        ids: SMALL_IDS,
    };

    fn one_fault(tables: &Tables, slice: Slice, names: &str) {
        let faults = structure_faults(tables, slice);
        assert_eq!(faults.len(), 1, "{faults:?}");
        assert!(faults[0].contains(names), "{faults:?}");
    }

    #[test]
    fn a_slice_is_an_s_and_two_digits() {
        assert_eq!(Slice::parse("S00"), Some(Slice(0)));
        assert_eq!(Slice::parse("S08"), Some(Slice(8)));
        assert_eq!(Slice::parse("S41"), Some(Slice(41)));
        for text in [
            "",
            "S",
            "S7",
            "S007",
            "s00",
            "S0a",
            "S-1",
            " S00",
            "S00\n",
            "unified gate",
        ] {
            assert_eq!(Slice::parse(text), None, "{text:?}");
        }
        assert!(Slice(0) < Slice(1) && Slice(9) < Slice(10));
    }

    #[test]
    fn agreeing_tables_have_no_fault() {
        assert_eq!(structure_faults(&SMALL, S00), Vec::<String>::new());
    }

    #[test]
    fn a_row_that_becomes_due_needs_a_binding() {
        // INV-T03 is first due at S01 and has no binding entry.
        one_fault(&SMALL, Slice(1), "INV-T03");
        // A gate is due only once approved, and a static row needs no binding.
        assert_eq!(structure_faults(&SMALL, Slice(0)), Vec::<String>::new());
    }

    #[test]
    fn the_registry_follows_the_id_list_in_content_and_order() {
        let missing = Tables {
            ids: "INV-T01\nINV-T02\nINV-T03\nINV-T04\nINV-T05\n",
            ..SMALL
        };
        one_fault(&missing, S00, "INV-T05");
        let extra = Tables {
            ids: "INV-T01\nINV-T02\nINV-T03\n",
            ..SMALL
        };
        one_fault(&extra, S00, "INV-T04");
        let reordered = Tables {
            ids: "INV-T02\nINV-T01\nINV-T03\nINV-T04\n",
            ..SMALL
        };
        assert!(!structure_faults(&reordered, S00).is_empty());
    }

    #[test]
    fn registry_ids_are_unique() {
        const TWICE: &[InvariantRow] = &[
            row("INV-T01", "S00", InvariantKind::Static),
            row("INV-T01", "S00", InvariantKind::Static),
        ];
        let tables = Tables {
            registry: TWICE,
            bindings: &[],
            ids: "INV-T01\nINV-T01\n",
        };
        one_fault(&tables, S00, "INV-T01");
    }

    #[test]
    fn a_binding_names_one_runtime_row() {
        const NO_ROW: &[Binding] = &[
            Binding {
                id: "INV-T02",
                check: passes,
            },
            Binding {
                id: "INV-T99",
                check: passes,
            },
        ];
        one_fault(
            &Tables {
                bindings: NO_ROW,
                ..SMALL
            },
            S00,
            "INV-T99",
        );

        const STATIC_ROW: &[Binding] = &[
            Binding {
                id: "INV-T01",
                check: passes,
            },
            Binding {
                id: "INV-T02",
                check: passes,
            },
        ];
        one_fault(
            &Tables {
                bindings: STATIC_ROW,
                ..SMALL
            },
            S00,
            "INV-T01",
        );

        const TWICE: &[Binding] = &[
            Binding {
                id: "INV-T02",
                check: passes,
            },
            Binding {
                id: "INV-T02",
                check: passes,
            },
        ];
        one_fault(
            &Tables {
                bindings: TWICE,
                ..SMALL
            },
            S00,
            "INV-T02",
        );
    }

    #[test]
    fn the_tables_of_the_tree_have_no_fault_at_slice_0() {
        assert_eq!(structure_faults(&TABLES, S00), Vec::<String>::new());
    }

    #[test]
    fn the_slice_0_runtime_rows_are_bound() {
        // Later slices bind more rows; these six stay bound.
        let bound: Vec<&str> = BINDINGS.iter().map(|binding| binding.id).collect();
        for id in [
            "INV-M02", "INV-M03", "INV-M04", "INV-M05", "INV-M06", "INV-A03",
        ] {
            assert!(bound.contains(&id), "{id} is bound");
        }
    }

    #[test]
    fn each_fixture_differs_from_the_tree_by_one_entry() {
        assert_eq!(FIXTURE_ROW_REMOVED.registry.len(), REGISTRY.len() - 1);
        assert!(BINDINGS.len() - FIXTURE_ROW_REMOVED.bindings.len() <= 1);
        assert_eq!(FIXTURE_DUE_ROW_UNBOUND.registry.len(), REGISTRY.len());
        assert_eq!(FIXTURE_DUE_ROW_UNBOUND.bindings.len(), BINDINGS.len() - 1);
        assert_eq!(FIXTURE_BINDING_WITHOUT_ROW.registry.len(), REGISTRY.len());
        assert_eq!(
            FIXTURE_BINDING_WITHOUT_ROW.bindings.len(),
            BINDINGS.len() + 1
        );
    }

    #[test]
    fn each_fixture_fails_for_its_own_reason() {
        one_fault(&FIXTURE_ROW_REMOVED, S00, "INV-X03");
        one_fault(&FIXTURE_DUE_ROW_UNBOUND, S00, "INV-M02");
        one_fault(&FIXTURE_BINDING_WITHOUT_ROW, S00, "INV-Z99");
    }

    // The S01 rows are bound only with the kernel's test fixtures.
    #[cfg(feature = "test-fixtures")]
    #[test]
    fn the_tables_of_the_tree_have_no_fault_at_slice_1() {
        assert_eq!(structure_faults(&TABLES, Slice(1)), Vec::<String>::new());
    }

    // The S01 rows are bound only with the kernel's test fixtures.
    #[cfg(feature = "test-fixtures")]
    #[test]
    fn the_slice_1_ledger_rows_are_bound() {
        let bound: Vec<&str> = BINDINGS.iter().map(|binding| binding.id).collect();
        for id in [
            "INV-L01", "INV-L02", "INV-L03", "INV-L04", "INV-L05", "INV-L13", "INV-L14", "INV-L16",
        ] {
            assert!(bound.contains(&id), "{id} is bound");
        }
        // The slice-0 bindings come first, INV-M02 first of all, as the
        // fixture of a due row with no binding entry expects.
        assert_eq!(BINDINGS[0].id, "INV-M02");
    }

    #[test]
    fn the_xtask_cases_are_runtime_rows_and_count_from_their_slice() {
        for case in XTASK_CASES {
            let row = REGISTRY
                .iter()
                .find(|row| row.id == case.id)
                .unwrap_or_else(|| panic!("{} is in the registry", case.id));
            assert_eq!(row.kind, InvariantKind::Runtime, "{}", case.id);
            assert!(Slice::parse(case.from).is_some(), "{}", case.id);
        }
        assert!(!xtask_case_counts("INV-L13", Slice(0)));
        assert!(xtask_case_counts("INV-L13", Slice(1)));
        assert!(!xtask_case_counts("INV-V07", Slice(2)));
        assert!(xtask_case_counts("INV-V07", Slice(3)));
        assert!(!xtask_case_counts("INV-C02", Slice(8)));
        assert!(xtask_case_counts("INV-C02", Slice(9)));
        assert!(!xtask_case_counts("INV-L14", Slice(41)));
    }

    #[test]
    fn inv_a03_harness_lists_every_invariant() {
        assert_eq!(inv_a03(S00), Ok(()));
    }

    #[test]
    fn a_slice_prints_as_it_is_written() {
        assert_eq!(Slice(0).to_string(), "S00");
        assert_eq!(Slice(41).to_string(), "S41");
    }
}
