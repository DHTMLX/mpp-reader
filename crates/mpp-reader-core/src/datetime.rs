use serde::{Serialize, Serializer};
use std::fmt;

/// A timezone-free civil date and time.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct DateTime {
    pub year: i32,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl DateTime {
    pub const fn new(year: i32, month: u8, day: u8, hour: u8, minute: u8, second: u8) -> Self {
        Self {
            year,
            month,
            day,
            hour,
            minute,
            second,
        }
    }

    pub(crate) fn from_project_days(day: u16, tenths: u16) -> Self {
        let (year, month, date) = civil_from_days(days_from_civil(1983, 12, 31) + i64::from(day));
        let seconds = (u32::from(tenths) * 6) % 86_400;
        Self::new(
            year,
            month,
            date,
            (seconds / 3600) as u8,
            ((seconds / 60) % 60) as u8,
            (seconds % 60) as u8,
        )
    }

    pub(crate) fn from_absolute_tenths(value: i32) -> Self {
        let total_seconds = i64::from(value) * 6;
        let day_delta = total_seconds.div_euclid(86_400);
        let seconds = total_seconds.rem_euclid(86_400) as u32;
        let (year, month, date) = civil_from_days(days_from_civil(1983, 12, 31) + day_delta);
        Self::new(
            year,
            month,
            date,
            (seconds / 3600) as u8,
            ((seconds / 60) % 60) as u8,
            (seconds % 60) as u8,
        )
    }
}

/// A timezone-free civil time of day.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct TimeOfDay {
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl TimeOfDay {
    pub const fn new(hour: u8, minute: u8, second: u8) -> Self {
        Self {
            hour,
            minute,
            second,
        }
    }

    /// Builds a time of day from tenths of a minute since midnight, wrapping at
    /// 24 hours as `mpp-14.md` §4.1 requires.
    pub(crate) fn from_tenths(tenths: u32) -> Self {
        let seconds = (tenths * 6) % 86_400;
        Self::new(
            (seconds / 3600) as u8,
            ((seconds / 60) % 60) as u8,
            (seconds % 60) as u8,
        )
    }
}

impl fmt::Display for TimeOfDay {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:02}:{:02}:{:02}", self.hour, self.minute, self.second)
    }
}

impl Serialize for TimeOfDay {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

impl fmt::Display for DateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{:04}-{:02}-{:02}T{:02}:{:02}:{:02}",
            self.year, self.month, self.day, self.hour, self.minute, self.second
        )
    }
}

impl Serialize for DateTime {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&self.to_string())
    }
}

// Howard Hinnant's civil calendar algorithms, using 1970-01-01 as day zero.
fn days_from_civil(year: i32, month: u8, day: u8) -> i64 {
    let year = year - i32::from(month <= 2);
    let era = i64::from(year).div_euclid(400);
    let yoe = i64::from(year) - era * 400;
    let mp = i64::from(month) + if month > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    era * 146_097 + yoe * 365 + yoe / 4 - yoe / 100 + doy - 719_468
}

fn civil_from_days(days: i64) -> (i32, u8, u8) {
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let mut year = (yoe + era * 400) as i32;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = mp + if mp < 10 { 3 } else { -9 };
    year += i32::from(month <= 2);
    (year, month as u8, day as u8)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn project_epoch_arithmetic_crosses_leap_years() {
        assert_eq!(
            DateTime::from_project_days(2, 0).to_string(),
            "1984-01-02T00:00:00"
        );
        assert_eq!(
            DateTime::from_project_days(60, 10).to_string(),
            "1984-02-29T00:01:00"
        );
    }

    #[test]
    fn absolute_tenths_support_negative_values() {
        assert_eq!(
            DateTime::from_absolute_tenths(-1).to_string(),
            "1983-12-30T23:59:54"
        );
    }

    #[test]
    fn time_of_day_wraps_at_midnight() {
        assert_eq!(TimeOfDay::from_tenths(4_800).to_string(), "08:00:00");
        assert_eq!(TimeOfDay::from_tenths(14_400).to_string(), "00:00:00");
    }
}
