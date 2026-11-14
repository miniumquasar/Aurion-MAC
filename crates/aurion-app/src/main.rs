//! The AURION desktop shell: a Tauri 2 binary and the composition root.
//!
//! At S00 it exposes one command, `dispatch`, with the single command
//! `selfcheck`. The report comes from the registry and runner in the library
//! of `aurion-cli`, the code that `aurion-cli selfcheck` runs.
#![forbid(unsafe_code)]
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::{Path, PathBuf};

use aurion_cli::channel::{SelfcheckReport, SelfcheckRequest};

/// `app/`, located from this crate's manifest directory at compile time.
/// `app/SLICE` and the check report are read from it at run time.
fn app_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
}

/// The single entry point of the command channel (D-169). The UI calls it
/// as `invoke("dispatch", { request: {} })`.
#[tauri::command]
fn dispatch(request: SelfcheckRequest) -> SelfcheckReport {
    let SelfcheckRequest {} = request;
    aurion_cli::selfcheck::run(&app_dir()).report
}

fn main() {
    tauri::Builder::default()
        .invoke_handler(tauri::generate_handler![dispatch])
        .run(tauri::generate_context!())
        .expect("AURION could not start");
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_dispatch_reply_equals_the_cli_json() {
        let reply =
            serde_json::to_string(&dispatch(SelfcheckRequest {})).expect("the report serialises");

        let arguments = ["selfcheck".to_owned(), "--json".to_owned()];
        let mut stdout = Vec::new();
        let mut stderr = Vec::new();
        aurion_cli::cli::run(&arguments, &mut stdout, &mut stderr);
        let printed = String::from_utf8(stdout).expect("the CLI prints UTF-8");

        assert_eq!(printed, format!("{reply}\n"));
    }
}
