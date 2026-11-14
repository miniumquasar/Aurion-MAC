//! The `aurion-cli` binary itself: its output forms and its exit code.
//!
//! These tests assert the structure of the harness only. They never assert
//! the status of a static row: that comes from the report that
//! `cargo xtask check-all` writes, which may or may not exist when the
//! tests run.
#![forbid(unsafe_code)]

use std::process::{Command, Output};

use aurion_l4_practice::commands::{SelfcheckReport, SelfcheckStatus};

fn aurion_cli(arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_aurion-cli"))
        .args(arguments)
        .output()
        .expect("the aurion-cli binary runs")
}

fn stdout_of(output: &Output) -> String {
    String::from_utf8(output.stdout.clone()).expect("UTF-8 on stdout")
}

#[test]
fn selfcheck_prints_75_tabbed_lines_in_the_order_of_the_id_list() {
    let output = aurion_cli(&["selfcheck"]);
    let stdout = stdout_of(&output);
    let ids: Vec<&str> = include_str!("../invariant_ids.txt").lines().collect();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 75);
    for (line, id) in lines.iter().zip(&ids) {
        let fields: Vec<&str> = line.split('\t').collect();
        assert_eq!(fields.len(), 4, "{line}");
        assert_eq!(fields[0], *id);
        assert!(["PASS", "FAIL", "PENDING"].contains(&fields[3]), "{line}");
    }

    let any_fail = lines.iter().any(|line| line.ends_with("\tFAIL"));
    assert_eq!(output.status.code(), Some(i32::from(any_fail)));
}

#[test]
fn selfcheck_json_prints_the_same_rows_as_the_text_form() {
    let text = stdout_of(&aurion_cli(&["selfcheck"]));
    let output = aurion_cli(&["selfcheck", "--json"]);
    let json = stdout_of(&output);
    assert_eq!(json.lines().count(), 1);
    let report: SelfcheckReport = serde_json::from_str(&json).expect("the report parses");
    // The slice is the one the tree is at, whichever that is.
    let slice = include_str!("../../../SLICE").trim();
    assert_eq!(report.slice, slice);

    let from_json: Vec<String> = report
        .rows
        .iter()
        .map(|row| {
            let status = match row.status {
                SelfcheckStatus::Pass => "PASS",
                SelfcheckStatus::Fail => "FAIL",
                SelfcheckStatus::Pending => "PENDING",
            };
            format!("{}\t{}\t{}\t{status}", row.id, row.name, row.first)
        })
        .collect();
    assert_eq!(from_json, text.lines().collect::<Vec<_>>());

    let any_fail = report
        .rows
        .iter()
        .any(|row| row.status == SelfcheckStatus::Fail);
    assert_eq!(output.status.code(), Some(i32::from(any_fail)));
}

#[test]
fn every_fail_row_has_its_cause_on_stderr() {
    let output = aurion_cli(&["selfcheck"]);
    let stdout = stdout_of(&output);
    let stderr = String::from_utf8(output.stderr).expect("UTF-8 on stderr");
    let failed: Vec<&str> = stdout
        .lines()
        .filter(|line| line.ends_with("\tFAIL"))
        .filter_map(|line| line.split('\t').next())
        .collect();
    let explained: Vec<&str> = stderr
        .lines()
        .filter_map(|line| line.split(": ").next())
        .collect();
    assert_eq!(explained, failed);
}

#[test]
fn an_unknown_command_line_is_exit_code_2() {
    let output = aurion_cli(&[]);
    assert_eq!(output.status.code(), Some(2));
    assert!(output.stdout.is_empty());
    let output = aurion_cli(&["selfcheck", "--yaml"]);
    assert_eq!(output.status.code(), Some(2));
}
