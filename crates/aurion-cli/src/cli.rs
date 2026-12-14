//! The command line of `aurion-cli`: `selfcheck [--json]` and
//! `script <name>`.

use std::io::Write;

use crate::{paths, script, selfcheck};

const USAGE: &str = "usage: aurion-cli selfcheck [--json]\n       aurion-cli script <name>\n       aurion-cli verify-trail <file>";

/// Runs `aurion-cli` with `arguments` (the program name left out), writing
/// to `stdout` and `stderr`, and returns the exit code.
///
/// `selfcheck` prints the text form and `selfcheck --json` the JSON form of
/// the report; each FAIL cause goes to `stderr` as `<id>: <cause>`; the exit
/// code is 0 when no row is FAIL, else 1 (D-145). The report comes through
/// the command registry (D-144).
///
/// `script <name>` runs a compiled script: exit code 0 when its results
/// match its golden file, else 1 with one line per difference on `stderr`.
///
/// An unknown script or command line is exit code 2.
pub fn run(arguments: &[String], stdout: &mut dyn Write, stderr: &mut dyn Write) -> u8 {
    let arguments: Vec<&str> = arguments.iter().map(String::as_str).collect();
    match arguments.as_slice() {
        ["selfcheck"] => run_selfcheck(false, stdout, stderr),
        ["selfcheck", "--json"] => run_selfcheck(true, stdout, stderr),
        ["script", name] => run_script(name, stderr),
        // The offline check of an exported audit trail: no vault, no key (S14).
        ["verify-trail", file] => run_verify_trail(file, stdout, stderr),
        // The development-only pack tool: writes one signed test pack.
        #[cfg(feature = "test-fixtures")]
        ["make-test-pack", name, file] => match crate::pack_tool::write_named(name, std::path::Path::new(file)) {
            Ok(()) => 0,
            Err(cause) => {
                let _ = writeln!(stderr, "{cause}");
                2
            }
        },
        // A demonstration vault to open in the application (development only).
        #[cfg(feature = "test-fixtures")]
        ["demo-vault", destination] => {
            match crate::s37_checks::write_demo_vault(std::path::Path::new(destination)) {
                Ok(()) => {
                    let _ = writeln!(
                        stdout,
                        "wrote {destination}; open it with the passphrase {}",
                        crate::s36_checks::DEMO_PASSPHRASE
                    );
                    0
                }
                Err(cause) => {
                    let _ = writeln!(stderr, "{cause}");
                    2
                }
            }
        }
        // An empty vault created at a past moment, to see an ended trial in the application.
        #[cfg(feature = "test-fixtures")]
        ["demo-vault", destination, "--created", created] => match write_empty_vault(destination, created) {
            Ok(()) => {
                let _ = writeln!(stdout, "wrote {destination}; open it with the passphrase {}", crate::s36_checks::DEMO_PASSPHRASE);
                0
            }
            Err(cause) => {
                let _ = writeln!(stderr, "{cause}");
                2
            }
        },
        // The stub of the local model, for the gate and for trying the classifier by hand.
        #[cfg(feature = "test-fixtures")]
        ["stub-model", port, mode] => crate::stub_model::run(port, mode, stderr),
        // The second process of the vault rows and scripts; not for people.
        #[cfg(feature = "test-fixtures")]
        ["vault-child", rest @ ..] => crate::vault_child::run(rest, stdout, stderr),
        // F3 (AC33): timed posting of the seeded journals at 10k, 100k or 1m rows.
        #[cfg(feature = "test-fixtures")]
        ["perf", scales @ ..] if !scales.is_empty() => crate::perf::run(scales, stdout, stderr),
        _ => {
            let _ = writeln!(stderr, "{USAGE}");
            2
        }
    }
}

/// Writes an empty vault created at `created` (a UTC time) to `destination`, which must not exist.
#[cfg(feature = "test-fixtures")]
fn write_empty_vault(destination: &str, created: &str) -> Result<(), String> {
    use aurion_l4_practice::commands::vault::{CloseReportView, CloseVaultArgs};
    let destination = std::path::Path::new(destination);
    if destination.exists() {
        return Err(format!("{} exists already", destination.display()));
    }
    let start = created.parse().map_err(|error| format!("{created}: {error}"))?;
    let mut fresh = crate::compose::FreshLedger::new(start)?;
    let _: CloseReportView = fresh
        .dispatch(aurion_l4_practice::commands::CommandName::CloseVault, &CloseVaultArgs {})
        .map_err(|error| error.to_string())?;
    crate::s36_checks::copy_folder(&fresh.vault_path(), destination)
}

fn run_selfcheck(json: bool, stdout: &mut dyn Write, stderr: &mut dyn Write) -> u8 {
    let outcome = match selfcheck::run_through_registry(&paths::app_dir()) {
        Ok(outcome) => outcome,
        Err(error) => {
            let _ = writeln!(stderr, "selfcheck cannot be dispatched: {error}");
            return 1;
        }
    };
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

/// `verify-trail <file>`: exit code 0 when the trail and its detached SHA-256 file verify (one line
/// on `stdout`), 1 with one line per problem on `stderr`, 2 when a file cannot be read.
fn run_verify_trail(file: &str, stdout: &mut dyn Write, stderr: &mut dyn Write) -> u8 {
    use crate::trail_tool::{TrailOutcome, verify_file};
    match verify_file(std::path::Path::new(file)) {
        TrailOutcome::Sound { rows, head_hash } => {
            let _ = writeln!(stdout, "the trail verifies: {rows} rows, head {head_hash}");
            0
        }
        TrailOutcome::Unsound(causes) => {
            for cause in causes {
                let _ = writeln!(stderr, "{cause}");
            }
            1
        }
        TrailOutcome::Unreadable(cause) => {
            let _ = writeln!(stderr, "{cause}");
            2
        }
    }
}

fn run_script(name: &str, stderr: &mut dyn Write) -> u8 {
    let Some(differences) = script::run(name) else {
        let _ = writeln!(
            stderr,
            "no script is named {name:?}; the scripts are {}",
            script::SCRIPTS.join(", ")
        );
        let _ = writeln!(stderr, "{USAGE}");
        return 2;
    };
    for difference in &differences {
        let _ = writeln!(stderr, "{difference}");
    }
    u8::from(!differences.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::paths::app_dir;
    use crate::selfcheck;
    use aurion_l4_practice::commands::{SelfcheckReport, SelfcheckStatus};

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
            &["script", "s01-golden-tb", "extra"],
            &["verify-trail"],
            &["verify-trail", "a", "b"],
        ] {
            let (code, stdout, stderr) = run_with(arguments);
            assert_eq!(code, 2, "{arguments:?}");
            assert_eq!(stdout, "", "{arguments:?}");
            assert!(
                stderr.contains("usage: aurion-cli selfcheck"),
                "{arguments:?}"
            );
            assert!(stderr.contains("aurion-cli script <name>"), "{arguments:?}");
        }
    }

    #[test]
    fn an_unknown_script_is_a_usage_error() {
        let (code, stdout, stderr) = run_with(&["script", "s99-nothing"]);
        assert_eq!(code, 2);
        assert_eq!(stdout, "");
        assert!(stderr.contains("s01-golden-tb"), "{stderr}");
        assert!(stderr.contains("usage: aurion-cli"), "{stderr}");
    }

    #[test]
    fn the_golden_script_matches_and_exits_0() {
        let (code, stdout, stderr) = run_with(&["script", "s01-golden-tb"]);
        assert_eq!(stderr, "");
        assert_eq!(stdout, "");
        assert_eq!(code, 0);
    }
}
