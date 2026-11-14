//! `aurion-cli`: the headless gate runner. `aurion-cli selfcheck` prints the
//! invariant table that the app shows on its Self-check screen.
#![forbid(unsafe_code)]

use std::io;
use std::process::ExitCode;

fn main() -> ExitCode {
    let arguments: Vec<String> = std::env::args().skip(1).collect();
    let code = aurion_cli::cli::run(
        &arguments,
        &mut io::stdout().lock(),
        &mut io::stderr().lock(),
    );
    ExitCode::from(code)
}
