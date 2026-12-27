//! Texas (`us-sales-tx`): the ids the engine needs and the data of the pack. The rules are
//! built from the Comptroller's rate file by `scripts/convert_tx_rates.py`; what that run
//! repaired and left out is in `data/tx/conversion-log.txt`.

use crate::State;

/// The cartridge id, equal to the manifest `cartridge_id` of the pack.
pub const ID: &str = "us-sales-tx";

/// `covers_from` of the pack: the first day of the rate file of the fourth quarter of 2026.
/// A pack floor, not a legal date (06, "United States", Backdating; US-U16).
pub const COVERS_FROM: &str = "2026-10-01";

/// The Texas sales and use tax return.
pub const RETURN: &str = "ustx.return";

/// The state rate.
pub const RATE_STATE: &str = "ustx.rate.state";

/// The most the local taxes of one place add up to.
pub const CAP_LOCAL: &str = "ustx.cap.local";

/// The start of the rule id of a local authority's rate; the seven-digit code follows.
pub const RATE_LOCAL: &str = "ustx.rate.local.";

/// The single local use tax rate a remote seller may elect.
pub const RATE_SINGLE_LOCAL: &str = "ustx.rate.single_local";

/// The deadline of the return: the day, the holidays and the dates the Comptroller prints.
pub const DUE: &str = "ustx.due";

/// The amounts that decide how often a return is filed; shown only.
pub const FREQUENCY: &str = "ustx.return.frequency";

/// What the engine knows of Texas.
pub static STATE: State = State {
    id: ID,
    code: "TX",
    obligation: RETURN,
    state_rate: RATE_STATE,
    local_cap: CAP_LOCAL,
    local_rate: RATE_LOCAL,
};

/// The dated rules (`rules` content class).
pub const RULES: &str = include_str!("../data/tx/rules.json");

/// Changes this pack tells the reader about (`watch_list`).
pub const WATCH_LIST: &str = include_str!("../data/tx/watch.json");

#[cfg(test)]
mod tests {
    use super::*;

    fn rules_that_start(with: &str) -> usize {
        RULES.matches(&format!("\"rule_id\": \"{with}")).count()
    }

    /// The counts are worked from docs/research/US.md, not from the file this crate ships:
    /// the rate file of quarter 20264 names 1,177 cities, 12 transit authorities, 127
    /// counties, 514 special purpose districts and 110 combined areas, and a 111th combined
    /// area in its one malformed row. Two codes of each of the first four kinds name no
    /// authority ("Error Tax", "Unspecified") and are left out. On 1 January 2027 two
    /// districts and three combined areas are new.
    #[test]
    fn the_pack_holds_one_rule_for_each_local_authority_of_the_rate_file() {
        for (first_digit, wanted) in [("2", 1175), ("3", 10), ("4", 125), ("5", 512 + 2), ("6", 111 + 3)] {
            assert_eq!(rules_that_start(&format!("{RATE_LOCAL}{first_digit}")), wanted, "{first_digit}");
        }
        assert_eq!(rules_that_start(RATE_LOCAL), 1938);
        // No special code and no row that names no authority is a local rule.
        for left_out in ["1555553", "1777779", "2254995", "2255002", "3999986", "3999995", "4999968", "4999977", "5888506", "5999502"] {
            assert_eq!(rules_that_start(&format!("{RATE_LOCAL}{left_out}")), 0, "{left_out}");
        }
        for id in [RATE_STATE, CAP_LOCAL, RATE_SINGLE_LOCAL, DUE, FREQUENCY] {
            assert_eq!(RULES.matches(&format!("\"rule_id\": \"{id}\"")).count(), 1, "{id}");
        }
        assert_eq!(RULES.matches("\"rule_id\"").count(), 1943);
    }

    /// The changes of 1 January 2027 the Comptroller's page lists: two rates, one abolished
    /// combined area, and the remote sellers' rate that was certified for 2026 only.
    #[test]
    fn the_changes_of_january_2027_are_later_versions() {
        assert_eq!(RULES.matches("\"valid_from\": \"2027-01-01\"").count(), 2 + 5 + 1 + 1);
        assert_eq!(RULES.matches("\"tombstone\": true").count(), 2);
        for abolished in ["ustx.rate.local.6079621", RATE_SINGLE_LOCAL] {
            let rule = RULES.split(&format!("\"rule_id\": \"{abolished}\"")).nth(1).expect("the rule");
            let rule = rule.split("\"rule_id\"").next().expect("its versions");
            assert!(rule.contains("\"version\": 2, \"valid_from\": \"2027-01-01\", \"tombstone\": true"), "{abolished}");
        }
        assert_eq!(WATCH_LIST.matches("\"date\"").count(), 2);
    }

    #[test]
    fn every_version_cites_its_source() {
        assert_eq!(RULES.matches("\"source\": \"[").count(), RULES.matches("\"version\":").count());
        assert_eq!(RULES.matches("\"version\":").count(), 1943 + 4);
    }
}
