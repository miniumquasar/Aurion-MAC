//! The command line of `aurion-cli`.

use std::io::Write;

use crate::{paths, selfcheck};

const USAGE: &str = "usage: aurion-cli selfcheck [--json]";

/// Runs `aurion-cli` with `arguments` (the program name left out), writing
/// to `stdout` and `stderr`, and returns the exit code.
///
/// `selfcheck` prints the text form and `selfcheck --json` the JSON form of
/// the report; each FAIL cause goes to `stderr` as `<id>: <cause>`; the exit
/// code is 0 when no row is FAIL, else 1 (D-145). An unknown command line
/// is exit code 2.
pub fn run(arguments: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> u8 {
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    let json = match arguments.as_slice() {
        ["selfcheck"] => false,
        ["selfcheck", "--json"] => true,
        _ => {
            let _ = writeln!(stderr, "{USAGE}");
            return 2;
        }
    };

    let outcome = selfcheck::run(&paths::app_dir());
    for cause in &outcome.causes {
        let _ = writeln!(stderr, "{}: {}", cause.id, cause.cause);
    }
    let _ = if json {
        writeln!(stdout, "{}", selfcheck::render_json(&outcome.report))
    } else {
        write!(stdout, "{}", selfcheck::render_text(&outcome.report))
    };
    u8::from(!outcome.causes.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::channel::{SelfcheckReport, SelfcheckStatus};
    use crate::paths::app_dir;
    use crate::selfcheck;

    fn run_with(arguments: &[&str]) -> (u8, String, String) {
        let arguments: Vec<String> = arguments
            .iter()
            .map(|argument| (*argument).to_owned())
            .collect();
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        let code = run(&arguments, &mut stdout, &mut stderr);
        (
            code,
            String::from_utf8(stdout).expect("UTF-8 on stdout"),
            String::from_utf8(stderr).expect("UTF-8 on stderr"),
        )
    }

    fn expected_code(report: &SelfcheckReport) -> u8 {
        let failed = report
            .rows
            .iter()
            .any(|row| row.status == SelfcheckStatus::Fail);
        u8::from(failed)
    }

    #[test]
    fn selfcheck_prints_the_text_form_of_the_run() {
        let outcome = selfcheck::run(&app_dir());
        let (code, stdout, stderr) = run_with(&["selfcheck"]);
        assert_eq!(stdout, selfcheck::render_text(&outcome.report));
        assert_eq!(stdout.lines().count(), 75);
        assert_eq!(code, expected_code(&outcome.report));
        let causes: Vec<String> = outcome
            .causes
            .iter()
            .map(|cause| format!("{}: {}", cause.id, cause.cause))
            .collect();
        assert_eq!(stderr.lines().collect::<Vec<_>>(), causes);
    }

    #[test]
    fn selfcheck_json_prints_the_report_on_one_line() {
        let outcome = selfcheck::run(&app_dir());
        let (code, stdout, _stderr) = run_with(&["selfcheck", "--json"]);
        assert_eq!(
            stdout,
            format!("{}\n", selfcheck::render_json(&outcome.report))
        );
        assert_eq!(code, expected_code(&outcome.report));
    }

    #[test]
    fn any_other_command_line_is_a_usage_error() {
        for arguments in [
            &[][..],
            &["selfcheck", "--yaml"],
            &["selfcheck", "--json", "extra"],
            &["--json"],
            &["script"],
        ] {
            let (code, stdout, stderr) = run_with(arguments);
            assert_eq!(code, 2, "{arguments:?}");
            assert_eq!(stdout, "", "{arguments:?}");
            assert!(
                stderr.contains("usage: aurion-cli selfcheck"),
                "{arguments:?}"
            );
        }
    }
}
