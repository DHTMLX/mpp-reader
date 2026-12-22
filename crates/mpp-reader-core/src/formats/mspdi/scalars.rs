//! MSPDI text values converted to the domain's raw units.
//!
//! - Dates are `xs:dateTime` civil values; a time zone suffix is ignored,
//!   because the domain has none.
//! - Durations and work are ISO 8601 durations (`PT8H0M0S`). A duration
//!   becomes tenths of a minute, work thousandths of a minute.
//! - Duration and lag format codes are the MPP duration unit codes, `+32`
//!   for estimated (`DurationFormat` 7 = days, 39 = estimated days), so the
//!   MPP decoder is reused.
//! - Units are decimal fractions (`0.50`), scaled by 10000.
//! - Costs are hundredths of a currency unit, as the domain stores them.
//! - Rates are currency per hour, and rate format codes are the MPP rate unit
//!   codes (2 = hours, 8 = flat).

use crate::domain::{Cost, Duration, Guid, Rate, Units, Work};
use crate::formats::mpp::scalars as mpp;
use crate::DateTime;

/// Duration unit code 7, days: the unit of a duration that has no format
/// element (assignment `Delay`), as in MPP.
pub(super) const DAYS: i16 = 7;

pub(super) fn integer(text: &str) -> Option<i64> {
    text.trim().parse().ok()
}

pub(super) fn number(text: &str) -> Option<f64> {
    text.trim()
        .parse::<f64>()
        .ok()
        .filter(|value| value.is_finite())
}

/// `0`/`1`, as Project writes booleans, or `false`/`true`.
pub(super) fn boolean(text: &str) -> Option<bool> {
    match text.trim() {
        "1" | "true" => Some(true),
        "0" | "false" => Some(false),
        _ => None,
    }
}

/// `YYYY-MM-DDTHH:MM:SS`, with optional fractional seconds and time zone, or
/// a date alone (midnight).
pub(super) fn date_time(text: &str) -> Option<DateTime> {
    let text = text.trim();
    let (date, time) = match text.split_once('T') {
        Some((date, time)) => (date, Some(time)),
        None => (text, None),
    };
    let mut parts = date.splitn(3, '-');
    let year: i32 = digits(parts.next()?, 4)?;
    let month: u8 = digits(parts.next()?, 2)?;
    let day: u8 = digits(parts.next()?, 2)?;
    if !(1..=12).contains(&month) || day == 0 || day > days_in_month(year, month) {
        return None;
    }
    let (hour, minute, second) = match time {
        Some(time) => {
            let time = time
                .trim_end_matches('Z')
                .split(['+', '-'])
                .next()
                .unwrap_or_default();
            let tenths = time_tenths(time)?;
            if tenths >= 14_400 {
                return None;
            }
            let seconds = time_seconds(time)?;
            (
                (seconds / 3600) as u8,
                ((seconds / 60) % 60) as u8,
                (seconds % 60) as u8,
            )
        }
        None => (0, 0, 0),
    };
    Some(DateTime::new(year, month, day, hour, minute, second))
}

/// A time of day `HH:MM:SS` in tenths of a minute since midnight. `24:00:00`
/// is accepted as the end of the day.
pub(super) fn time_tenths(text: &str) -> Option<u32> {
    let seconds = time_seconds(text)?;
    (seconds <= 86_400).then_some(seconds / 6)
}

fn time_seconds(text: &str) -> Option<u32> {
    let mut parts = text.trim().splitn(3, ':');
    let hour: u32 = digits(parts.next()?, 2)?;
    let minute: u32 = digits(parts.next()?, 2)?;
    let second = match parts.next() {
        Some(second) => second.split('.').next()?.parse::<u32>().ok()?,
        None => 0,
    };
    if hour > 24 || minute > 59 || second > 59 || (hour == 24 && (minute, second) != (0, 0)) {
        return None;
    }
    Some(hour * 3600 + minute * 60 + second)
}

fn digits<T: std::str::FromStr>(text: &str, width: usize) -> Option<T> {
    (text.len() == width && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
}

fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        2 if year % 4 == 0 && (year % 100 != 0 || year % 400 == 0) => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// An ISO 8601 duration (`PT8H30M0S`, `-PT1H`, `P2DT4H`) in minutes. A day
/// is 24 hours. Years and months have no fixed length and are rejected.
pub(super) fn iso_minutes(text: &str) -> Option<f64> {
    let text = text.trim();
    let (negative, text) = match text.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, text),
    };
    let text = text.strip_prefix('P')?;
    let (date, time) = match text.split_once('T') {
        Some((date, time)) => (date, time),
        None => (text, ""),
    };
    let mut minutes = 0.0;
    let mut seen = false;
    for (part, designators) in [
        (date, &[('D', 1_440.0)][..]),
        (time, &[('H', 60.0), ('M', 1.0), ('S', 1.0 / 60.0)][..]),
    ] {
        let mut rest = part;
        for &(designator, scale) in designators {
            if let Some(position) = rest.find(designator) {
                let value: f64 = rest[..position].parse().ok()?;
                if !value.is_finite() || value < 0.0 {
                    return None;
                }
                minutes += value * scale;
                rest = &rest[position + 1..];
                seen = true;
            }
        }
        if !rest.is_empty() {
            return None;
        }
    }
    // Finite parts can still add up to infinity.
    (seen && minutes.is_finite()).then_some(if negative { -minutes } else { minutes })
}

/// A duration element with its format code: tenths of a minute.
pub(super) fn duration(text: &str, code: i16) -> Option<Duration> {
    let tenths = (iso_minutes(text)? * 10.0).round();
    Some(mpp::duration_value(tenths as i64, code))
}

/// A duration stored as an integer count of tenths of a minute (`LinkLag`,
/// `LevelingDelay`, `Delay`).
pub(super) fn tenths(text: &str, code: i16) -> Option<Duration> {
    integer(text).map(|raw| mpp::duration_value(raw, code))
}

/// `None` when a finite number overflows in the domain's scale.
fn scaled(value: f64, factor: f64) -> Option<f64> {
    Some(value * factor).filter(|raw| raw.is_finite())
}

pub(super) fn work(text: &str) -> Option<Work> {
    scaled(iso_minutes(text)?, 1_000.0).map(|raw| Work { raw })
}

pub(super) fn cost(text: &str) -> Option<Cost> {
    number(text).map(|raw| Cost { raw })
}

pub(super) fn units(text: &str) -> Option<Units> {
    scaled(number(text)?, 10_000.0).map(|raw| Units { raw })
}

pub(super) fn rate(text: &str, code: i16) -> Option<Rate> {
    number(text).map(|raw| Rate {
        raw,
        unit: mpp::rate_unit(code),
    })
}

/// A format code element (`DurationFormat`, `LagFormat`, `StandardRateFormat`).
pub(super) fn code(text: &str) -> Option<i16> {
    integer(text).and_then(|value| i16::try_from(value).ok())
}

/// A GUID in its textual form, braces optional. The bytes are kept in
/// textual order, as `Guid` serializes them.
pub(super) fn guid(text: &str) -> Option<Guid> {
    let text = text.trim().trim_start_matches('{').trim_end_matches('}');
    let groups: Vec<&str> = text.split('-').collect();
    if groups.iter().map(|group| group.len()).collect::<Vec<_>>() != [8, 4, 4, 4, 12] {
        return None;
    }
    let hex: String = groups.concat();
    let mut bytes = [0u8; 16];
    for (index, byte) in bytes.iter_mut().enumerate() {
        *byte = u8::from_str_radix(hex.get(index * 2..index * 2 + 2)?, 16).ok()?;
    }
    Some(Guid(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{BaseUnit, RateUnit, Unit};

    #[test]
    fn dates_are_civil_and_validated() {
        assert_eq!(
            date_time("2027-01-04T08:00:00").map(|value| value.to_string()),
            Some("2027-01-04T08:00:00".into())
        );
        assert_eq!(
            date_time("2024-02-29T23:59:30.5+02:00").map(|value| value.to_string()),
            Some("2024-02-29T23:59:30".into())
        );
        assert_eq!(
            date_time("2027-01-04").map(|value| value.to_string()),
            Some("2027-01-04T00:00:00".into())
        );
        assert_eq!(date_time("2023-02-29T00:00:00"), None);
        assert_eq!(date_time("2027-13-01T00:00:00"), None);
        assert_eq!(date_time("2027-01-04T24:00:00"), None);
        assert_eq!(date_time("tomorrow"), None);
    }

    #[test]
    fn times_of_day_are_tenths_of_a_minute() {
        assert_eq!(time_tenths("08:00:00"), Some(4_800));
        assert_eq!(time_tenths("00:00:00"), Some(0));
        assert_eq!(time_tenths("24:00:00"), Some(14_400));
        assert_eq!(time_tenths("24:01:00"), None);
    }

    #[test]
    fn a_number_that_overflows_its_scale_is_not_read() {
        assert_eq!(units("1e300").unwrap().raw, 1e300 * 10_000.0);
        assert_eq!(units("1e305"), None);
        assert_eq!(units("-1e305"), None);
        // Overflows in thousandths of a minute, and already in minutes.
        assert_eq!(work("PT0H1e306M0S"), None);
        assert_eq!(work("PT1e308H0M0S"), None);
        assert_eq!(iso_minutes("PT1e308H0M0S"), None);
    }

    #[test]
    fn iso_durations_become_tenths_and_thousandths_of_a_minute() {
        let days = Unit {
            base: BaseUnit::Days,
            elapsed: false,
        };
        let value = duration("PT40H0M0S", 7).unwrap();
        assert_eq!(
            (value.raw, value.unit, value.estimated),
            (24_000, days, false)
        );
        let value = duration("PT8H0M0S", 39).unwrap();
        assert_eq!((value.raw, value.estimated), (4_800, true));
        assert_eq!(duration("-PT8H0M0S", 7).unwrap().raw, -4_800);
        assert_eq!(duration("P1DT0H0M0S", 8).unwrap().raw, 14_400);
        assert_eq!(duration("PT0H0M30S", 3).unwrap().raw, 5);
        assert_eq!(work("PT1H40M0S").unwrap().raw, 100_000.0);
        assert_eq!(work("PT0H0M0S").unwrap().raw, 0.0);
        assert_eq!(duration("P1Y", 7), None);
        assert_eq!(duration("PT", 7), None);
        assert_eq!(duration("8h", 7), None);
    }

    #[test]
    fn integer_durations_keep_their_tenths() {
        let lag = tenths("-4800", 7).unwrap();
        assert_eq!((lag.raw, lag.unit.base), (-4_800, BaseUnit::Days));
        assert!(tenths("9600", 8).unwrap().unit.elapsed);
    }

    #[test]
    fn units_costs_and_rates_use_domain_scales() {
        assert_eq!(units("0.50").unwrap().raw, 5_000.0);
        assert_eq!(units("2").unwrap().raw, 20_000.0);
        assert_eq!(cost("200000").unwrap().as_major_units(), 2_000.0);
        assert_eq!(cost("NaN"), None);
        let rate = rate("40", 2).unwrap();
        assert_eq!(rate.raw, 40.0);
        assert_eq!(
            rate.unit,
            RateUnit::Time(Unit {
                base: BaseUnit::Hours,
                elapsed: false
            })
        );
        assert_eq!(super::rate("3", 8).unwrap().unit, RateUnit::Flat);
    }

    #[test]
    fn guids_keep_textual_byte_order() {
        let value = guid("{000039B7-8BBE-4CEB-82C4-FA8C0B400057}").unwrap();
        assert_eq!(value.0[0..4], [0x00, 0x00, 0x39, 0xB7]);
        assert_eq!(value.0[15], 0x57);
        assert_eq!(guid("000039B7-8BBE-4CEB-82C4"), None);
        assert_eq!(guid("zz0039B7-8BBE-4CEB-82C4-FA8C0B400057"), None);
    }

    #[test]
    fn booleans_and_codes() {
        assert_eq!(boolean("1"), Some(true));
        assert_eq!(boolean("false"), Some(false));
        assert_eq!(boolean("2"), None);
        assert_eq!(code("39"), Some(39));
        assert_eq!(code("70000"), None);
    }
}
