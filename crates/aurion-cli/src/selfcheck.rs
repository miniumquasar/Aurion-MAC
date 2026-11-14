//! The selfcheck runner.
//!
//! It is run for the slice named in `app/SLICE`. A registry row whose first
//! slice is that slice or an earlier one is due: a runtime row runs the
//! check function bound to its id, a static row reads its result from the
//! report that `cargo xtask check-all` writes. A row that is not due prints
//! PENDING with its slice or gate.

use std::cell::Cell;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;
use std::sync::Once;

use serde::Deserialize;

use crate::channel::{InvariantKind, SelfcheckReport, SelfcheckRow, SelfcheckStatus};
use crate::harness::{Slice, Tables};

/// The result of one selfcheck run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Outcome {
    /// The report: the same value for `aurion-cli selfcheck --json` and for
    /// the app's `dispatch`.
    pub report: SelfcheckReport,
    /// The cause of every FAIL row, in registry order.
    pub causes: Vec<Cause>,
}

/// Why one invariant failed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cause {
    /// The invariant id.
    pub id: String,
    /// The cause, as one line of text.
    pub cause: String,
}

/// Runs the harness of the tree for the slice named in `<app_dir>/SLICE`.
pub fn run(app_dir: &Path) -> Outcome {
    run_tables(&crate::harness::TABLES, app_dir)
}

/// One entry of the report that `cargo xtask check-all` writes.
#[derive(Debug, Deserialize)]
struct StaticEntry {
    id: String,
    result: String,
    #[serde(default)]
    cause: String,
}

/// The report of `cargo xtask check-all`, by invariant id.
type StaticResults = BTreeMap<String, StaticEntry>;

const REPORT: &str = "target/aurion-checks.json";

/// Reads the slice id of `<app_dir>/SLICE`.
fn read_slice(app_dir: &Path) -> Result<Slice, String> {
    let text = fs::read_to_string(app_dir.join("SLICE"))
        .map_err(|error| format!("app/SLICE cannot be read: {error}"))?;
    Slice::parse(text.trim())
        .ok_or_else(|| format!("app/SLICE holds {:?}, which is not a slice id", text.trim()))
}

/// Reads the report of the static checks from `<app_dir>/target/`.
fn read_static_results(app_dir: &Path) -> Result<StaticResults, String> {
    let path = app_dir.join("target").join("aurion-checks.json");
    let text = fs::read_to_string(path)
        .map_err(|error| format!("{REPORT} cannot be read ({error}); run cargo xtask check-all"))?;
    let entries: Vec<StaticEntry> = serde_json::from_str(&text).map_err(|error| {
        format!("{REPORT} cannot be parsed ({error}); run cargo xtask check-all")
    })?;
    let mut results = StaticResults::new();
    for entry in entries {
        match results.get_mut(&entry.id) {
            None => {
                results.insert(entry.id.clone(), entry);
            }
            // An id listed twice has no one result, whichever entry comes
            // last: this is not a report that check-all wrote.
            Some(first) => {
                first.result = "FAIL".to_owned();
                first.cause = format!("more than one entry in {REPORT}; run cargo xtask check-all");
            }
        }
    }
    Ok(results)
}

thread_local! {
    /// Set while a check function runs on this thread. Its panic is then
    /// the cause of a FAIL row and is not printed by the panic hook.
    static IN_CHECK: Cell<bool> = const { Cell::new(false) };
}

/// Makes the panic hook silent for a panic inside a check function, so
/// that standard error holds only `<id>: <cause>` lines. Installed once;
/// every other panic is reported as before.
fn quiet_checks() {
    static INSTALLED: Once = Once::new();
    // Without unwinding a panic cannot become a FAIL row, so its message
    // must stay visible.
    if !cfg!(panic = "unwind") {
        return;
    }
    INSTALLED.call_once(|| {
        let previous = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if !IN_CHECK.with(Cell::get) {
                previous(info);
            }
        }));
    });
}

/// The result of a due static row: its entry in the report. A missing
/// report or a missing entry is a failure.
fn static_result(results: &Result<StaticResults, String>, id: &str) -> Result<(), String> {
    let results = results.as_ref().map_err(Clone::clone)?;
    match results.get(id) {
        None => Err(format!("no entry in {REPORT}; run cargo xtask check-all")),
        Some(entry) if entry.result == "PASS" => Ok(()),
        Some(entry) if entry.cause.is_empty() => Err(format!(
            "the entry in {REPORT} has the result {:?}",
            entry.result
        )),
        Some(entry) => Err(entry.cause.clone()),
    }
}

/// The result of a due runtime row: its bound check function, run for
/// `slice`. A row with no binding fails as unbound; a check that panics
/// fails.
fn runtime_result(tables: &Tables, id: &str, slice: Slice) -> Result<(), String> {
    let binding = tables
        .bindings
        .iter()
        .find(|binding| binding.id == id)
        .ok_or_else(|| "no check is bound to this invariant (unbound)".to_owned())?;
    let check = binding.check;
    quiet_checks();
    // The flag is put back as it was, so a run inside a check stays quiet.
    let outer = IN_CHECK.with(|flag| flag.replace(true));
    let result = std::panic::catch_unwind(move || check(slice));
    IN_CHECK.with(|flag| flag.set(outer));
    result.unwrap_or_else(|payload| {
        let message = payload
            .downcast_ref::<&str>()
            .map(|message| (*message).to_owned())
            .or_else(|| payload.downcast_ref::<String>().cloned())
            .unwrap_or_else(|| "no message".to_owned());
        Err(format!("the check panicked: {message}"))
    })
}

/// Runs a harness for the slice named in `<app_dir>/SLICE`.
pub fn run_tables(tables: &Tables, app_dir: &Path) -> Outcome {
    let slice = read_slice(app_dir);
    let static_results = read_static_results(app_dir);

    let mut rows = Vec::with_capacity(tables.registry.len());
    let mut causes = Vec::new();
    for row in tables.registry {
        let result = match &slice {
            Err(error) => Err(error.clone()),
            Ok(current) => {
                let due = Slice::parse(row.first).is_some_and(|first| first <= *current);
                if !due {
                    Ok(SelfcheckStatus::Pending)
                } else {
                    match row.kind {
                        InvariantKind::Runtime => runtime_result(tables, row.id, *current),
                        InvariantKind::Static => static_result(&static_results, row.id),
                    }
                    .map(|()| SelfcheckStatus::Pass)
                }
            }
        };
        let status = result.unwrap_or_else(|cause| {
            causes.push(Cause {
                id: row.id.to_owned(),
                cause: cause.split_whitespace().collect::<Vec<_>>().join(" "),
            });
            SelfcheckStatus::Fail
        });
        rows.push(SelfcheckRow {
            id: row.id.to_owned(),
            name: row.name.to_owned(),
            first: row.first.to_owned(),
            kind: row.kind,
            status,
        });
    }

    let slice = match slice {
        Ok(slice) => slice.to_string(),
        Err(_) => "unknown".to_owned(),
    };
    Outcome {
        report: SelfcheckReport { slice, rows },
        causes,
    }
}

/// The text form: one line per row in registry order,
/// `<id>\t<name>\t<first>\t<status>`, with no header or footer (D-145).
pub fn render_text(report: &SelfcheckReport) -> String {
    let mut text = String::new();
    for row in &report.rows {
        let status = match row.status {
            SelfcheckStatus::Pass => "PASS",
            SelfcheckStatus::Fail => "FAIL",
            SelfcheckStatus::Pending => "PENDING",
        };
        text.push_str(&format!(
            "{}\t{}\t{}\t{status}\n",
            row.id, row.name, row.first
        ));
    }
    text
}

/// The JSON form: the `SelfcheckReport` on one line.
pub fn render_json(report: &SelfcheckReport) -> String {
    serde_json::to_string(report).expect("a report of text fields serialises")
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::harness::{Binding, TABLES};
    use crate::registry::{InvariantRow, REGISTRY};
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU64, Ordering};

    /// A scratch `app/` directory, removed when dropped.
    pub(crate) struct ScratchApp {
        path: PathBuf,
    }

    impl ScratchApp {
        pub(crate) fn new(slice: Option<&str>, report: Option<&str>) -> ScratchApp {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            // A fresh directory: a name left behind by a killed run is
            // never reused.
            let path = loop {
                let path = std::env::temp_dir().join(format!(
                    "aurion-cli-test-{}-{}",
                    std::process::id(),
                    NEXT.fetch_add(1, Ordering::Relaxed)
                ));
                match fs::create_dir(&path) {
                    Ok(()) => break path,
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => {}
                    Err(error) => panic!("a scratch directory: {error}"),
                }
            };
            fs::create_dir(path.join("target")).expect("a target directory");
            if let Some(slice) = slice {
                fs::write(path.join("SLICE"), slice).expect("a SLICE file");
            }
            if let Some(report) = report {
                fs::write(path.join("target").join("aurion-checks.json"), report)
                    .expect("a report file");
            }
            ScratchApp { path }
        }

        pub(crate) fn path(&self) -> &Path {
            &self.path
        }
    }

    impl Drop for ScratchApp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.path);
        }
    }

    const ALL_PASS: &str = r#"[
        {"id": "INV-A01", "result": "PASS", "cause": ""},
        {"id": "INV-A02", "result": "PASS", "cause": ""},
        {"id": "INV-M01", "result": "PASS", "cause": ""},
        {"id": "INV-A04", "result": "PASS", "cause": ""}
    ]"#;

    const SLICE_0: [&str; 10] = [
        "INV-M01", "INV-M02", "INV-M03", "INV-M04", "INV-M05", "INV-M06", "INV-A01", "INV-A02",
        "INV-A03", "INV-A04",
    ];

    fn status_of(outcome: &Outcome, id: &str) -> SelfcheckStatus {
        outcome
            .report
            .rows
            .iter()
            .find(|row| row.id == id)
            .unwrap_or_else(|| panic!("{id} is in the report"))
            .status
    }

    fn cause_of<'a>(outcome: &'a Outcome, id: &str) -> &'a str {
        &outcome
            .causes
            .iter()
            .find(|cause| cause.id == id)
            .unwrap_or_else(|| panic!("{id} has a cause"))
            .cause
    }

    #[test]
    fn at_slice_0_the_ten_due_rows_pass_and_every_other_row_is_pending() {
        let app = ScratchApp::new(Some("S00\n"), Some(ALL_PASS));
        let outcome = run(app.path());
        assert_eq!(outcome.report.slice, "S00");
        assert_eq!(outcome.causes, Vec::new());
        assert_eq!(outcome.report.rows.len(), REGISTRY.len());
        for (row, registered) in outcome.report.rows.iter().zip(REGISTRY) {
            assert_eq!(row.id, registered.id);
            assert_eq!(row.name, registered.name);
            assert_eq!(row.first, registered.first);
            assert_eq!(row.kind, registered.kind);
            let expected = if SLICE_0.contains(&registered.id) {
                SelfcheckStatus::Pass
            } else {
                SelfcheckStatus::Pending
            };
            assert_eq!(row.status, expected, "{}", row.id);
        }
    }

    #[test]
    fn a_missing_report_fails_the_static_rows_only() {
        let app = ScratchApp::new(Some("S00"), None);
        let outcome = run(app.path());
        for id in ["INV-M01", "INV-A01", "INV-A02", "INV-A04"] {
            assert_eq!(status_of(&outcome, id), SelfcheckStatus::Fail, "{id}");
            assert!(
                cause_of(&outcome, id).contains("aurion-checks.json"),
                "{id}"
            );
        }
        for id in [
            "INV-M02", "INV-M03", "INV-M04", "INV-M05", "INV-M06", "INV-A03",
        ] {
            assert_eq!(status_of(&outcome, id), SelfcheckStatus::Pass, "{id}");
        }
        assert_eq!(outcome.causes.len(), 4);
        assert_eq!(status_of(&outcome, "INV-C05"), SelfcheckStatus::Pending);
    }

    #[test]
    fn a_failing_or_missing_entry_fails_its_row_with_the_cause() {
        let report = r#"[
            {"id": "INV-A01", "result": "FAIL", "cause": "tree: a -> b is not an allowed dependency"},
            {"id": "INV-A02", "result": "PASS", "cause": ""},
            {"id": "INV-M01", "result": "PASS", "cause": ""}
        ]"#;
        let app = ScratchApp::new(Some("S00"), Some(report));
        let outcome = run(app.path());
        assert_eq!(status_of(&outcome, "INV-A01"), SelfcheckStatus::Fail);
        assert_eq!(
            cause_of(&outcome, "INV-A01"),
            "tree: a -> b is not an allowed dependency"
        );
        assert_eq!(status_of(&outcome, "INV-A04"), SelfcheckStatus::Fail);
        assert!(cause_of(&outcome, "INV-A04").contains("no entry"));
        assert_eq!(status_of(&outcome, "INV-A02"), SelfcheckStatus::Pass);
        assert_eq!(status_of(&outcome, "INV-M01"), SelfcheckStatus::Pass);
        let failed: Vec<&str> = outcome
            .causes
            .iter()
            .map(|cause| cause.id.as_str())
            .collect();
        assert_eq!(failed, ["INV-A01", "INV-A04"]);
    }

    #[test]
    fn a_result_other_than_pass_is_a_failure() {
        let report = r#"[{"id": "INV-M01", "result": "pass", "cause": ""}]"#;
        let app = ScratchApp::new(Some("S00"), Some(report));
        assert_eq!(
            status_of(&run(app.path()), "INV-M01"),
            SelfcheckStatus::Fail
        );
    }

    #[test]
    fn a_report_that_cannot_be_read_fails_the_static_rows() {
        let app = ScratchApp::new(Some("S00"), Some("not json"));
        let outcome = run(app.path());
        assert_eq!(status_of(&outcome, "INV-A02"), SelfcheckStatus::Fail);
        assert!(cause_of(&outcome, "INV-A02").contains("aurion-checks.json"));
        assert_eq!(status_of(&outcome, "INV-M02"), SelfcheckStatus::Pass);
    }

    #[test]
    fn a_slice_that_cannot_be_read_fails_every_row() {
        for slice in [None, Some("slice zero"), Some("")] {
            let app = ScratchApp::new(slice, Some(ALL_PASS));
            let outcome = run(app.path());
            assert_eq!(outcome.causes.len(), REGISTRY.len());
            assert!(
                outcome
                    .report
                    .rows
                    .iter()
                    .all(|row| row.status == SelfcheckStatus::Fail)
            );
            assert!(cause_of(&outcome, "INV-X03").contains("SLICE"));
        }
    }

    fn passes(_slice: Slice) -> Result<(), String> {
        Ok(())
    }

    #[test]
    fn a_due_runtime_row_with_no_binding_fails_as_unbound() {
        const fn runtime(id: &'static str, first: &'static str) -> InvariantRow {
            InvariantRow {
                id,
                name: "a_test_row",
                first,
                kind: InvariantKind::Runtime,
            }
        }
        const ROWS: &[InvariantRow] = &[
            runtime("INV-T01", "S00"),
            runtime("INV-T02", "S01"),
            runtime("INV-T03", "S02"),
        ];
        const BOUND: &[Binding] = &[Binding {
            id: "INV-T01",
            check: passes,
        }];
        let tables = Tables {
            registry: ROWS,
            bindings: BOUND,
            ids: "INV-T01\nINV-T02\nINV-T03\n",
        };

        // At S00 the second row is not due.
        let app = ScratchApp::new(Some("S00"), Some("[]"));
        let outcome = run_tables(&tables, app.path());
        assert_eq!(status_of(&outcome, "INV-T02"), SelfcheckStatus::Pending);
        assert_eq!(outcome.causes, Vec::new());

        // At S01 it is due, and no check is bound to it.
        let app = ScratchApp::new(Some("S01"), Some("[]"));
        let outcome = run_tables(&tables, app.path());
        assert_eq!(outcome.report.slice, "S01");
        assert_eq!(status_of(&outcome, "INV-T01"), SelfcheckStatus::Pass);
        assert_eq!(status_of(&outcome, "INV-T02"), SelfcheckStatus::Fail);
        assert!(cause_of(&outcome, "INV-T02").contains("unbound"));
        assert_eq!(status_of(&outcome, "INV-T03"), SelfcheckStatus::Pending);
    }

    #[test]
    fn an_id_listed_twice_in_the_report_fails_whatever_the_order() {
        let fail_then_pass = r#"[
            {"id": "INV-M01", "result": "FAIL", "cause": "x"},
            {"id": "INV-M01", "result": "PASS", "cause": ""},
            {"id": "INV-A01", "result": "PASS", "cause": ""}
        ]"#;
        let pass_then_fail = r#"[
            {"id": "INV-M01", "result": "PASS", "cause": ""},
            {"id": "INV-M01", "result": "FAIL", "cause": "x"},
            {"id": "INV-A01", "result": "PASS", "cause": ""}
        ]"#;
        let pass_twice = r#"[
            {"id": "INV-M01", "result": "PASS", "cause": ""},
            {"id": "INV-M01", "result": "PASS", "cause": ""}
        ]"#;
        for report in [fail_then_pass, pass_then_fail, pass_twice] {
            let app = ScratchApp::new(Some("S00"), Some(report));
            let outcome = run(app.path());
            assert_eq!(status_of(&outcome, "INV-M01"), SelfcheckStatus::Fail);
            assert!(cause_of(&outcome, "INV-M01").contains("more than one entry"));
        }
        let app = ScratchApp::new(Some("S00"), Some(fail_then_pass));
        assert_eq!(
            status_of(&run(app.path()), "INV-A01"),
            SelfcheckStatus::Pass
        );
    }

    fn fails(_slice: Slice) -> Result<(), String> {
        Err("first line\nsecond line".to_owned())
    }

    fn panics(_slice: Slice) -> Result<(), String> {
        panic!("a check that panics")
    }

    #[test]
    fn a_failing_or_panicking_check_is_a_fail_with_a_one_line_cause() {
        const ROWS: &[InvariantRow] = &[
            InvariantRow {
                id: "INV-T01",
                name: "fails",
                first: "S00",
                kind: InvariantKind::Runtime,
            },
            InvariantRow {
                id: "INV-T02",
                name: "panics",
                first: "S00",
                kind: InvariantKind::Runtime,
            },
        ];
        const BOUND: &[Binding] = &[
            Binding {
                id: "INV-T01",
                check: fails,
            },
            Binding {
                id: "INV-T02",
                check: panics,
            },
        ];
        let tables = Tables {
            registry: ROWS,
            bindings: BOUND,
            ids: "INV-T01\nINV-T02\n",
        };
        let app = ScratchApp::new(Some("S00"), Some("[]"));
        let outcome = run_tables(&tables, app.path());
        assert_eq!(status_of(&outcome, "INV-T01"), SelfcheckStatus::Fail);
        assert_eq!(cause_of(&outcome, "INV-T01"), "first line second line");
        assert_eq!(status_of(&outcome, "INV-T02"), SelfcheckStatus::Fail);
        assert_eq!(
            cause_of(&outcome, "INV-T02"),
            "the check panicked: a check that panics"
        );
    }

    #[test]
    fn the_text_form_is_one_tabbed_line_per_row_with_no_header_or_footer() {
        let app = ScratchApp::new(Some("S00"), Some(ALL_PASS));
        let report = run(app.path()).report;
        let text = render_text(&report);
        assert!(text.ends_with('\n'));
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 75);
        for (line, registered) in lines.iter().zip(TABLES.registry) {
            let fields: Vec<&str> = line.split('\t').collect();
            assert_eq!(fields.len(), 4, "{line}");
            assert_eq!(fields[0], registered.id);
            assert_eq!(fields[1], registered.name);
            assert_eq!(fields[2], registered.first);
            assert!(["PASS", "FAIL", "PENDING"].contains(&fields[3]), "{line}");
        }
        assert_eq!(lines[0], "INV-M01\tmoney_has_no_float_path\tS00\tPASS");
        assert_eq!(
            lines[74],
            "INV-X03\tsecond_book_is_second_pipeline_not_copy\tmulti-book gate\tPENDING"
        );
    }

    #[test]
    fn the_json_form_is_the_report_on_one_line() {
        let app = ScratchApp::new(Some("S00"), Some(ALL_PASS));
        let report = run(app.path()).report;
        let json = render_json(&report);
        assert!(!json.contains('\n'));
        assert!(json.starts_with(
            r#"{"slice":"S00","rows":[{"id":"INV-M01","name":"money_has_no_float_path","first":"S00","kind":"static","status":"PASS"},"#
        ));
        let back: SelfcheckReport = serde_json::from_str(&json).expect("the JSON form parses");
        assert_eq!(back, report);
    }
}
