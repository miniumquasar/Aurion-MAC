//! Calendar dates and UTC instants, with their canonical text forms (D-147).
//!
//! L1 reads no clock: every value here is an input.

use std::fmt;
use std::str::FromStr;

use serde::{Deserialize, Deserializer, Serialize, Serializer};
use time::{Month, PrimitiveDateTime, Time};

use crate::LedgerError;

/// A calendar date. Canonical form `YYYY-MM-DD`, years 0001 to 9999.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Date(time::Date);

impl Date {
    /// The date of a year, month (1 to 12) and day, when there is one.
    pub fn from_ymd(year: i32, month: u8, day: u8) -> Option<Date> {
        if !(1..=9999).contains(&year) {
            return None;
        }
        let month = Month::try_from(month).ok()?;
        time::Date::from_calendar_date(year, month, day)
            .ok()
            .map(Date)
    }

    /// The year, 1 to 9999.
    pub fn year(self) -> i32 {
        self.0.year()
    }

    /// The month, 1 to 12.
    pub fn month(self) -> u8 {
        u8::from(self.0.month())
    }

    /// The day of the month, from 1.
    pub fn day(self) -> u8 {
        self.0.day()
    }

    /// This date moved by `days` (negative for earlier), when it stays in range.
    pub fn add_days(self, days: i64) -> Option<Date> {
        let julian = i64::from(self.0.to_julian_day()).checked_add(days)?;
        let julian = i32::try_from(julian).ok()?;
        let moved = time::Date::from_julian_day(julian).ok()?;
        if (1..=9999).contains(&moved.year()) {
            Some(Date(moved))
        } else {
            None
        }
    }

    /// The first day of this date's month.
    pub fn month_start(self) -> Date {
        Date(
            time::Date::from_calendar_date(self.0.year(), self.0.month(), 1)
                .unwrap_or(self.0),
        )
    }

    /// The last day of this date's month.
    pub fn month_end(self) -> Date {
        let last = self.0.month().length(self.0.year());
        Date(
            time::Date::from_calendar_date(self.0.year(), self.0.month(), last)
                .unwrap_or(self.0),
        )
    }

    /// The number of calendar months from this date's month to `later`'s month,
    /// both included: January to March is 3.
    pub fn months_through(self, later: Date) -> i64 {
        (i64::from(later.year()) * 12 + i64::from(later.month()))
            - (i64::from(self.year()) * 12 + i64::from(self.month()))
            + 1
    }

    /// The number of days from `earlier` to this date: positive when this date is
    /// later, negative when it is earlier, 0 for the same date.
    pub fn days_since(self, earlier: Date) -> i64 {
        i64::from(self.0.to_julian_day()) - i64::from(earlier.0.to_julian_day())
    }
}

/// The digits of `text` as a number, when `text` is exactly `width` ASCII
/// digits.
fn digits(text: &str, width: usize) -> Option<u32> {
    if text.len() != width || !text.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    text.parse().ok()
}

impl FromStr for Date {
    type Err = LedgerError;

    /// Reads the canonical form `YYYY-MM-DD` and nothing else.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let mut parts = text.split('-');
        let (Some(year), Some(month), Some(day), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(LedgerError::ShapeInvalid);
        };
        let year = digits(year, 4).and_then(|year| i32::try_from(year).ok());
        let month = digits(month, 2).and_then(|month| u8::try_from(month).ok());
        let day = digits(day, 2).and_then(|day| u8::try_from(day).ok());
        match (year, month, day) {
            (Some(year), Some(month), Some(day)) => {
                Date::from_ymd(year, month, day).ok_or(LedgerError::ShapeInvalid)
            }
            _ => Err(LedgerError::ShapeInvalid),
        }
    }
}

impl fmt::Display for Date {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{:04}-{:02}-{:02}",
            self.year(),
            self.month(),
            self.day()
        )
    }
}

impl Serialize for Date {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for Date {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse()
            .map_err(|_| serde::de::Error::custom("a date is YYYY-MM-DD"))
    }
}

/// An instant in UTC, to the second. Canonical form RFC 3339 with the
/// suffix `Z`: `2030-01-05T09:00:00Z`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct UtcTimestamp(PrimitiveDateTime);

impl UtcTimestamp {
    /// The instant of a UTC date and a time of day.
    pub fn from_date_and_time(date: Date, hour: u8, minute: u8, second: u8) -> Option<Self> {
        let time = Time::from_hms(hour, minute, second).ok()?;
        Some(UtcTimestamp(PrimitiveDateTime::new(date.0, time)))
    }

    /// The instant a number of whole seconds after 1970-01-01T00:00:00Z,
    /// when it lies in the years 0001 to 9999. The composition root builds
    /// the system clock's value with it; L1 itself reads no clock.
    pub fn from_unix_seconds(seconds: i64) -> Option<Self> {
        let instant = time::OffsetDateTime::from_unix_timestamp(seconds).ok()?;
        if !(1..=9999).contains(&instant.year()) {
            return None;
        }
        Some(UtcTimestamp(PrimitiveDateTime::new(
            instant.date(),
            instant.time(),
        )))
    }

    /// The whole seconds from 1970-01-01T00:00:00Z to the instant.
    pub fn unix_seconds(self) -> i64 {
        self.0.assume_utc().unix_timestamp()
    }

    /// The UTC calendar date of the instant.
    pub fn date(self) -> Date {
        Date(self.0.date())
    }
}

impl FromStr for UtcTimestamp {
    type Err = LedgerError;

    /// Reads the canonical form `YYYY-MM-DDTHH:MM:SSZ` and nothing else.
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let invalid = LedgerError::ShapeInvalid;
        let body = text.strip_suffix('Z').ok_or(invalid.clone())?;
        let (date, time) = body.split_once('T').ok_or(invalid.clone())?;
        let date: Date = date.parse()?;
        let mut parts = time.split(':');
        let (Some(hour), Some(minute), Some(second), None) =
            (parts.next(), parts.next(), parts.next(), parts.next())
        else {
            return Err(invalid);
        };
        let field = |text: &str| digits(text, 2).and_then(|value| u8::try_from(value).ok());
        match (field(hour), field(minute), field(second)) {
            (Some(hour), Some(minute), Some(second)) => {
                UtcTimestamp::from_date_and_time(date, hour, minute, second).ok_or(invalid)
            }
            _ => Err(invalid),
        }
    }
}

impl fmt::Display for UtcTimestamp {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            formatter,
            "{}T{:02}:{:02}:{:02}Z",
            self.date(),
            self.0.hour(),
            self.0.minute(),
            self.0.second()
        )
    }
}

impl Serialize for UtcTimestamp {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

impl<'de> Deserialize<'de> for UtcTimestamp {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let text = String::deserialize(deserializer)?;
        text.parse()
            .map_err(|_| serde::de::Error::custom("a UTC time is YYYY-MM-DDTHH:MM:SSZ"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_reads_and_writes_its_canonical_form() {
        let date: Date = "2030-01-05".parse().expect("a date");
        assert_eq!((date.year(), date.month(), date.day()), (2030, 1, 5));
        assert_eq!(date.to_string(), "2030-01-05");
        let first: Date = "0001-01-01".parse().expect("the first date");
        assert_eq!(first.to_string(), "0001-01-01");
        let last: Date = "9999-12-31".parse().expect("the last date");
        assert_eq!(last.to_string(), "9999-12-31");
    }

    #[test]
    fn a_date_outside_the_canonical_form_is_refused() {
        for text in [
            "",
            "2030-1-05",
            "2030-01-5",
            "30-01-05",
            "2030/01/05",
            "2030-01-05 ",
            " 2030-01-05",
            "2030-01-05T00:00:00Z",
            "2030-13-01",
            "2030-02-30",
            "2031-02-29",
            "0000-01-01",
            "+030-01-05",
            "2030-01-05-01",
            "２０３０-01-05",
        ] {
            assert_eq!(
                text.parse::<Date>(),
                Err(LedgerError::ShapeInvalid),
                "{text:?}"
            );
        }
        assert!("2032-02-29".parse::<Date>().is_ok());
    }

    #[test]
    fn dates_order_by_calendar() {
        let early: Date = "2030-01-31".parse().expect("a date");
        let late: Date = "2030-02-01".parse().expect("a date");
        assert!(early < late);
    }

    #[test]
    fn a_utc_time_reads_and_writes_its_canonical_form() {
        let instant: UtcTimestamp = "2030-01-05T09:00:00Z".parse().expect("an instant");
        assert_eq!(instant.to_string(), "2030-01-05T09:00:00Z");
        assert_eq!(instant.date().to_string(), "2030-01-05");
        let late: UtcTimestamp = "2030-12-31T23:59:59Z".parse().expect("an instant");
        assert_eq!(late.to_string(), "2030-12-31T23:59:59Z");
        assert!(instant < late);
    }

    #[test]
    fn a_utc_time_outside_the_canonical_form_is_refused() {
        for text in [
            "",
            "2030-01-05",
            "2030-01-05T09:00:00",
            "2030-01-05T09:00:00+00:00",
            "2030-01-05T09:00:00.000Z",
            "2030-01-05t09:00:00Z",
            "2030-01-05 09:00:00Z",
            "2030-01-05T9:00:00Z",
            "2030-01-05T24:00:00Z",
            "2030-01-05T09:60:00Z",
            "2030-01-05T09:00:60Z",
            "2030-01-05T09:00Z",
            "2030-01-05T09:00:00:00Z",
            "2030-02-30T09:00:00Z",
        ] {
            assert_eq!(
                text.parse::<UtcTimestamp>(),
                Err(LedgerError::ShapeInvalid),
                "{text:?}"
            );
        }
    }

    #[test]
    fn unix_seconds_become_a_utc_time() {
        let epoch = UtcTimestamp::from_unix_seconds(0).expect("the epoch");
        assert_eq!(epoch.to_string(), "1970-01-01T00:00:00Z");
        // 2030-01-05T09:00:00Z is 1893834000 seconds after the epoch.
        let instant = UtcTimestamp::from_unix_seconds(1_893_834_000).expect("an instant");
        assert_eq!(instant.to_string(), "2030-01-05T09:00:00Z");
        assert_eq!(UtcTimestamp::from_unix_seconds(i64::MAX), None);
        assert_eq!(UtcTimestamp::from_unix_seconds(i64::MIN), None);
    }

    #[test]
    fn dates_and_times_cross_serde_as_text() {
        let date: Date = "2030-01-05".parse().expect("a date");
        assert_eq!(
            serde_json::to_string(&date).expect("serialises"),
            "\"2030-01-05\""
        );
        let back: Date = serde_json::from_str("\"2030-01-05\"").expect("deserialises");
        assert_eq!(back, date);
        assert!(serde_json::from_str::<Date>("\"2030-1-5\"").is_err());
        assert!(serde_json::from_str::<Date>("20300105").is_err());

        let instant: UtcTimestamp = "2030-01-05T09:00:00Z".parse().expect("an instant");
        assert_eq!(
            serde_json::to_string(&instant).expect("serialises"),
            "\"2030-01-05T09:00:00Z\""
        );
        let back: UtcTimestamp =
            serde_json::from_str("\"2030-01-05T09:00:00Z\"").expect("deserialises");
        assert_eq!(back, instant);
    }
}
