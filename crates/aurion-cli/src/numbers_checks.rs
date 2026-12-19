//! F2 (AC32): independent numbers. A seeded generator builds synthetic journals; the input digest
//! is the SHA-256 of the generator version, the seed and the canonical rows, so two builds under
//! the same seed and version give the same digest. The expected balances are summed by the
//! generator itself, in whole pence, without the ledger, and the ledger's trial balance is compared
//! with them. A copy of the expected values with one penny moved between two accounts still
//! balances, and the comparison still finds it. Without expected values the figures are withheld.

use std::collections::BTreeMap;

use aurion_l1_ledger::posting::{DateRange, PeriodSelector, TrialBalance};
use aurion_l4_practice::commands::CommandName;
use aurion_l4_practice::commands::args::TrialBalanceArgs;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::period_checks::Lab;

/// Changes whenever `generate` would give other rows for the same seed.
pub(crate) const GENERATOR_VERSION: &str = "aurion.synthetic-journals.v1";
const ACCOUNTS: [&str; 4] = ["1010", "3000", "4000", "6000"];

/// One generated journal: its day of January 2030, the debit and credit accounts, the pence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Row {
    pub(crate) day: u64,
    pub(crate) debit: &'static str,
    pub(crate) credit: &'static str,
    pub(crate) pence: i64,
}

/// splitmix64: small and fixed, so the rows depend only on the seed and the version.
fn next(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
    z ^ (z >> 31)
}

/// `count` journals under `seed`, oldest first.
pub(crate) fn generate(seed: u64, count: usize) -> Vec<Row> {
    let mut state = seed;
    let mut rows: Vec<Row> = (0..count)
        .map(|_| {
            let day = 1 + next(&mut state) % 31;
            let debit = usize::try_from(next(&mut state) % 4).unwrap_or(0);
            let credit = (debit + 1 + usize::try_from(next(&mut state) % 3).unwrap_or(0)) % 4;
            let pence = 1 + i64::try_from(next(&mut state) % 999_999).unwrap_or(0);
            Row { day, debit: ACCOUNTS[debit], credit: ACCOUNTS[credit], pence }
        })
        .collect();
    rows.sort_by_key(|row| row.day);
    rows
}

/// The SHA-256 of the generator version, the seed and the rows.
pub(crate) fn input_digest(seed: u64, rows: &[Row]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(format!("{GENERATOR_VERSION}\n{seed}\n"));
    for row in rows {
        hasher.update(format!("{}|{}|{}|{}\n", row.day, row.debit, row.credit, row.pence));
    }
    hasher.finalize().iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The balance of each account, summed from the rows alone.
pub(crate) fn expected(rows: &[Row]) -> BTreeMap<&'static str, i64> {
    let mut sums = BTreeMap::new();
    for row in rows {
        *sums.entry(row.debit).or_insert(0) += row.pence;
        *sums.entry(row.credit).or_insert(0) -= row.pence;
    }
    sums
}

fn pounds(pence: i64) -> String {
    let sign = if pence < 0 { "-" } else { "" };
    format!("{sign}{}.{:02}", pence.abs() / 100, pence.abs() % 100)
}

/// Posts `rows` in a new vault and reads each account's January balance from the trial balance.
pub(crate) fn post(rows: &[Row]) -> Result<BTreeMap<&'static str, i64>, String> {
    post_timed(rows).map(|(balances, ..)| balances)
}

/// [`post`], with the microseconds each journal took to save and post (F3).
/// The ledger balance per account, each post's microseconds, the trial balance's milliseconds and
/// each search's microseconds.
type Timed = (BTreeMap<&'static str, i64>, Vec<u128>, u128, Vec<u128>);

/// Also returns the milliseconds the month's trial balance took over the posted book.
pub(crate) fn post_timed(rows: &[Row]) -> Result<Timed, String> {
    let mut lab = Lab::new(None)?;
    let mut micros = Vec::with_capacity(rows.len());
    for (index, row) in rows.iter().enumerate() {
        lab.at(&format!("2030-01-{:02}T10:00:00Z", row.day))?;
        let started = std::time::Instant::now();
        lab.journal(&format!("2030-01-{:02}", row.day), row.debit, row.credit, &pounds(row.pence), false)?
            .map_err(|code| format!("row {index}: {code}"))?;
        micros.push(started.elapsed().as_micros());
    }
    let report = std::time::Instant::now();
    let balance: TrialBalance = lab.send(
        CommandName::TrialBalance,
        &TrialBalanceArgs {
            selector: PeriodSelector::Range(DateRange {
                start: "2030-01-01".parse().map_err(|_| "a date")?,
                end: "2030-01-31".parse().map_err(|_| "a date")?,
            }),
        },
    )?;
    let report_ms = report.elapsed().as_millis();
    let searched = search_timed(&mut lab, rows)?;
    let mut actual = BTreeMap::new();
    for code in ACCOUNTS {
        let id = lab.account(code)?;
        actual.insert(code, balance.rows.iter().filter(|row| row.account_id == id).map(|row| row.balance.minor).sum());
    }
    Ok((actual, micros, report_ms, searched))
}

/// Each account whose ledger balance differs from the expected one; withheld without expected values.
pub(crate) fn compare(expected: &BTreeMap<&str, i64>, actual: &BTreeMap<&str, i64>) -> Result<Vec<String>, String> {
    if expected.is_empty() {
        return Err("withheld: no approved expected values to compare with".to_owned());
    }
    let codes: std::collections::BTreeSet<&str> = expected.keys().chain(actual.keys()).copied().collect();
    Ok(codes
        .into_iter()
        .filter_map(|code| {
            let (want, got) = (expected.get(code).copied().unwrap_or(0), actual.get(code).copied().unwrap_or(0));
            (want != got).then(|| format!("{code}: expected {}, ledger {}", pounds(want), pounds(got)))
        })
        .collect())
}

/// `independent-numbers`.
pub fn independent_numbers() -> Result<Value, String> {
    const SEED: u64 = 20_300_101;
    const ROWS: usize = 60;
    let first = generate(SEED, ROWS);
    let second = generate(SEED, ROWS);
    let want = expected(&first);
    let ledger_first = post(&first)?;
    let ledger_second = post(&second)?;
    let mut altered = want.clone();
    *altered.entry("1010").or_insert(0) += 1;
    *altered.entry("6000").or_insert(0) -= 1;
    let outcome = |result: Result<Vec<String>, String>| result.map_or_else(Value::from, Value::from);
    Ok(json!({
        "script": "independent-numbers",
        "note": "Acceptance case AC32 on synthetic journals. The digest pins the generator; the expected balances are summed by the generator, not read from the ledger.",
        "generator_version": GENERATOR_VERSION,
        "seed": SEED,
        "rows": ROWS,
        "input_digest": input_digest(SEED, &first),
        "same_seed_same_digest": input_digest(SEED, &first) == input_digest(SEED, &second),
        "other_seed_other_digest": input_digest(SEED + 1, &generate(SEED + 1, ROWS)) != input_digest(SEED, &first),
        "expected_balance_to_zero": want.values().sum::<i64>() == 0,
        "ledger_builds_equal": ledger_first == ledger_second,
        "differences": outcome(compare(&want, &ledger_first)),
        "altered_copy_balances_to_zero": altered.values().sum::<i64>() == 0,
        "altered_copy_differences": outcome(compare(&altered, &ledger_first)),
        "without_expected_values": outcome(compare(&BTreeMap::new(), &ledger_first)),
    }))
}

/// §28 local search over the posted book: twenty searches, half for the word every generated
/// journal carries (the widest match) and half for one generated row's amount. Each answer is
/// checked: a full first page for the word, and only documents of that amount for the amount.
fn search_timed(lab: &mut Lab, rows: &[Row]) -> Result<Vec<u128>, String> {
    use aurion_l6_readmodels::search::{PAGE, SearchPostingsArgs, SearchPostingsView};
    let mut micros = Vec::new();
    for index in 0..20 {
        let row = &rows[index * rows.len() / 20];
        let text = if index % 2 == 0 { "Journal".to_owned() } else { pounds(row.pence) };
        let started = std::time::Instant::now();
        let view: SearchPostingsView =
            lab.send(CommandName::SearchPostings, &SearchPostingsArgs { text: text.clone(), skip: None })?;
        micros.push(started.elapsed().as_micros());
        let right = if index % 2 == 0 {
            view.hits.len() == PAGE.min(rows.len()) && view.next_skip.is_some() == (rows.len() > PAGE)
        } else {
            !view.hits.is_empty() && view.hits.iter().all(|hit| hit.amount == text)
        };
        if !right {
            return Err(format!("search for {text} gave {} hits", view.hits.len()));
        }
    }
    Ok(micros)
}

#[cfg(test)]
mod tests {
    /// AC32: the independent numbers match their golden file.
    #[test]
    fn ac32_independent_numbers_match_their_golden_file() {
        let differences = crate::script::run("independent-numbers").expect("a script");
        assert!(differences.is_empty(), "{differences:?}");
    }
}
