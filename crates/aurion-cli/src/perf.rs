//! F3 (AC33): performance with equal results. `aurion-cli perf <rows>…` posts the seeded journals
//! of `numbers_checks` through the command path, times each journal (draft and post), checks the
//! balances against the generator's own sums, and compares p50, p95 and the total with the stored
//! budget. A scale of 10k, 100k or 1m that was not asked for, or did not finish, stays pending.
//! The report is `target/aurion-perf.json`; the exit code is 1 on a regression, a mismatch or a
//! failed run.
//!
//! shortcut: no memory or disk figures are measured; add them when the owner sets a budget for them.

use std::io::Write;
use std::time::Instant;

use serde_json::{Value, json};

use crate::numbers_checks::{GENERATOR_VERSION, compare, expected, generate, input_digest, post_timed};

const SCALES: [usize; 3] = [10_000, 100_000, 1_000_000];
const SEED: u64 = 20_300_101;
const BUDGET: &str = include_str!("../perf-budget.json");

/// p50 and p95 of `micros`, which is sorted in place.
fn percentiles(micros: &mut [u128]) -> (u128, u128) {
    micros.sort_unstable();
    let at = |percent: usize| {
        let index = (micros.len() * percent / 100).min(micros.len().saturating_sub(1));
        micros.get(index).copied().unwrap_or(0)
    };
    (at(50), at(95))
}

/// One scale, posted in a new vault.
fn measure(rows: usize) -> Result<Value, String> {
    let data = generate(SEED, rows);
    let started = Instant::now();
    let (actual, mut micros, report_ms, mut searched) = post_timed(&data)?;
    let total_ms = started.elapsed().as_millis();
    let (p50, p95) = percentiles(&mut micros);
    let (search_p50, search_p95) = percentiles(&mut searched);
    let differences = compare(&expected(&data), &actual)?;
    Ok(json!({
        "input_digest": input_digest(SEED, &data),
        "canonical_match": differences.is_empty(),
        "differences": differences,
        "p50_us": p50,
        "p95_us": p95,
        "total_ms": total_ms,
        // One timed trial balance over the whole posted month; not a percentile.
        "trial_balance_ms": report_ms,
        // §28 local search: twenty searches of the posted book, first page each.
        "search_p50_us": search_p50,
        "search_p95_us": search_p95,
    }))
}

/// The state of a measured scale against its budget: any of `p95_us`, `total_ms`, `search_p95_us`
/// and `trial_balance_ms`, each checked only when the budget names it.
fn state(measured: &Value, budget: Option<&Value>) -> String {
    if measured["canonical_match"] != json!(true) {
        return "mismatch".to_owned();
    }
    let Some(budget) = budget else {
        return "unbudgeted".to_owned();
    };
    let over: Vec<&str> = ["p95_us", "total_ms", "search_p95_us", "trial_balance_ms"]
        .into_iter()
        .filter(|key| match (measured[*key].as_u64(), budget[*key].as_u64()) {
            (Some(value), Some(limit)) => value > limit,
            _ => false,
        })
        .collect();
    if over.is_empty() { "passed".to_owned() } else { format!("regressed: {}", over.join(", ")) }
}

/// `perf <rows>…`: measures the asked scales and writes the report.
pub fn run(arguments: &[&str], stdout: &mut dyn Write, stderr: &mut dyn Write) -> u8 {
    let report_path = crate::paths::app_dir().join("target").join("aurion-perf.json");
    let _ = std::fs::remove_file(&report_path);
    let mut asked = Vec::new();
    for argument in arguments {
        match argument.parse::<usize>() {
            Ok(rows) if SCALES.contains(&rows) => asked.push(rows),
            _ => {
                let _ = writeln!(stderr, "perf: {argument} is not one of 10000, 100000, 1000000");
                return 2;
            }
        }
    }
    let budget: Value = match serde_json::from_str(BUDGET) {
        Ok(budget) => budget,
        Err(error) => {
            let _ = writeln!(stderr, "perf: perf-budget.json cannot be read: {error}");
            return 2;
        }
    };
    let mut scales = serde_json::Map::new();
    let mut failed = false;
    for rows in SCALES {
        let entry = if asked.contains(&rows) {
            let _ = writeln!(stderr, "perf: posting {rows} journals");
            match measure(rows) {
                Ok(mut measured) => {
                    let verdict = state(&measured, budget["scales"].get(rows.to_string()));
                    failed |= verdict == "mismatch" || verdict.starts_with("regressed");
                    measured["state"] = json!(verdict);
                    measured["budget"] = budget["scales"].get(rows.to_string()).cloned().unwrap_or(Value::Null);
                    measured
                }
                Err(cause) => {
                    failed = true;
                    json!({ "state": format!("failed: {cause}") })
                }
            }
        } else {
            json!({ "state": "pending" })
        };
        scales.insert(rows.to_string(), entry);
    }
    let report = json!({
        "generator_version": GENERATOR_VERSION,
        "seed": SEED,
        "build": if cfg!(debug_assertions) { "debug" } else { "release" },
        "os": std::env::consts::OS,
        "arch": std::env::consts::ARCH,
        "cores": std::thread::available_parallelism().map_or(0, std::num::NonZero::get),
        "scales": scales,
    });
    let text = format!("{report:#}\n");
    let _ = stdout.write_all(text.as_bytes());
    if let Err(error) = std::fs::write(&report_path, text) {
        let _ = writeln!(stderr, "perf: {}: {error}", report_path.display());
        return 2;
    }
    u8::from(failed)
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    /// Percentiles, and a measurement over its budget or with other results, are reported.
    #[test]
    fn percentiles_and_budget_states() {
        assert_eq!(super::percentiles(&mut [5, 1, 3, 2, 4]), (3, 5));
        let measured = json!({"canonical_match": true, "p95_us": 900, "total_ms": 50});
        assert_eq!(super::state(&measured, Some(&json!({"p95_us": 1000, "total_ms": 60}))), "passed");
        assert_eq!(super::state(&measured, Some(&json!({"p95_us": 800, "total_ms": 60}))), "regressed: p95_us");
        assert_eq!(super::state(&measured, None), "unbudgeted");
        let reported = json!({"canonical_match": true, "search_p95_us": 600_000, "trial_balance_ms": 50});
        let targets = json!({"search_p95_us": 500_000, "trial_balance_ms": 2000});
        assert_eq!(super::state(&reported, Some(&targets)), "regressed: search_p95_us");
        assert_eq!(super::state(&json!({"canonical_match": false}), None), "mismatch");
    }
}
