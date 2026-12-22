use crate::domain::{Accrual, BaseUnit, CostRateTableId, Duration, Guid, RateUnit, Unit};
use crate::DateTime;

pub(crate) fn i16(bytes: &[u8]) -> Option<i16> {
    Some(i16::from_le_bytes(bytes.get(..2)?.try_into().ok()?))
}
pub(crate) fn u16(bytes: &[u8]) -> Option<u16> {
    Some(u16::from_le_bytes(bytes.get(..2)?.try_into().ok()?))
}
pub(crate) fn i32(bytes: &[u8]) -> Option<i32> {
    Some(i32::from_le_bytes(bytes.get(..4)?.try_into().ok()?))
}
/// A finite number. NaN and infinities are damage and give `None`;
/// [`is_non_finite`] tells them from a missing value.
pub(crate) fn f64(bytes: &[u8]) -> Option<f64> {
    stored_f64(bytes).filter(|value| value.is_finite())
}
pub(crate) fn is_non_finite(bytes: &[u8]) -> bool {
    stored_f64(bytes).is_some_and(|value| !value.is_finite())
}
fn stored_f64(bytes: &[u8]) -> Option<f64> {
    Some(f64::from_le_bytes(bytes.get(..8)?.try_into().ok()?))
}

pub(crate) fn compact_timestamp(bytes: &[u8]) -> Option<DateTime> {
    let tenths = match u16(bytes)? {
        u16::MAX => 0,
        value => value,
    };
    let days = u16(bytes.get(2..)?)?;
    if matches!(days, 0 | 1 | u16::MAX) || (days < 100 && !tenths.is_multiple_of(10)) {
        return None;
    }
    Some(DateTime::from_project_days(days, tenths))
}

#[allow(dead_code)]
pub(crate) fn date(bytes: &[u8]) -> Option<DateTime> {
    let days = u16(bytes)?;
    (days != u16::MAX).then(|| DateTime::from_project_days(days, 0))
}

#[allow(dead_code)]
pub(crate) fn time_of_day(bytes: &[u8]) -> Option<(u8, u8, u8)> {
    let seconds = (u32::from(u16(bytes)?) * 6) % 86_400;
    Some((
        (seconds / 3600) as u8,
        ((seconds / 60) % 60) as u8,
        (seconds % 60) as u8,
    ))
}

pub(crate) fn absolute_timestamp(bytes: &[u8]) -> Option<DateTime> {
    Some(DateTime::from_absolute_tenths(i32(bytes)?))
}

pub(crate) fn utf16(bytes: &[u8]) -> String {
    let words = bytes
        .as_chunks::<2>()
        .0
        .iter()
        .map(|pair| u16::from_le_bytes(*pair))
        .take_while(|word| *word != 0);
    String::from_utf16_lossy(&words.collect::<Vec<_>>())
}

pub(crate) fn guid(bytes: &[u8]) -> Option<Guid> {
    let raw: [u8; 16] = bytes.get(..16)?.try_into().ok()?;
    if raw == [0; 16] {
        return None;
    }
    let mut value = raw;
    value[..4].reverse();
    value[4..6].reverse();
    value[6..8].reverse();
    Some(Guid(value))
}

/// Decodes a duration, honouring the `-1` absent sentinel (§4.2).
pub(crate) fn duration(raw: i64, code: i16) -> Option<Duration> {
    if raw == -1 {
        return None;
    }
    Some(duration_value(raw, code))
}

/// Decodes a duration in a position where `-1` is an ordinary value rather than
/// an absence sentinel, such as relation lag (§10).
pub(crate) fn duration_value(raw: i64, code: i16) -> Duration {
    let code = code as u16;
    let low = code & 0x1f;
    let (base, elapsed) = match low {
        3 => (BaseUnit::Minutes, false),
        4 => (BaseUnit::Minutes, true),
        5 => (BaseUnit::Hours, false),
        6 => (BaseUnit::Hours, true),
        7 => (BaseUnit::Days, false),
        8 => (BaseUnit::Days, true),
        9 => (BaseUnit::Weeks, false),
        10 => (BaseUnit::Weeks, true),
        11 => (BaseUnit::Months, false),
        12 => (BaseUnit::Months, true),
        19 => (BaseUnit::Percent, false),
        20 => (BaseUnit::Percent, true),
        21 => (BaseUnit::ProjectDefault, false),
        other => (BaseUnit::Unknown(i64::from(other)), false),
    };
    Duration {
        raw,
        unit: Unit { base, elapsed },
        estimated: code & 0x20 != 0,
    }
}

pub(crate) fn general_unit(code: i16) -> Unit {
    let (base, elapsed) = match code as u16 {
        1 => (BaseUnit::Minutes, false),
        2 | u16::MAX => (BaseUnit::Hours, false),
        3 => (BaseUnit::Days, false),
        4 => (BaseUnit::Weeks, false),
        5 => (BaseUnit::Months, false),
        6 => (BaseUnit::Percent, false),
        7 => (BaseUnit::Years, false),
        8 => (BaseUnit::Minutes, true),
        9 => (BaseUnit::Hours, true),
        10 => (BaseUnit::Days, true),
        11 => (BaseUnit::Weeks, true),
        12 => (BaseUnit::Months, true),
        13 => (BaseUnit::Years, true),
        14 => (BaseUnit::Percent, true),
        raw => (BaseUnit::Unknown(i64::from(raw)), false),
    };
    Unit { base, elapsed }
}

/// Rate-unit fields (§4.4): the general enumeration for codes 1–7 and
/// `0xFFFF`, and code 8 for a flat rate with no time unit. Project offers no
/// elapsed unit for a rate, so codes 9–14 are kept as unknown, like any other
/// code.
pub(crate) fn rate_unit(code: i16) -> RateUnit {
    match code as u16 {
        8 => RateUnit::Flat,
        1..=7 | u16::MAX => RateUnit::Time(general_unit(code)),
        raw => RateUnit::Time(Unit {
            base: BaseUnit::Unknown(i64::from(raw)),
            elapsed: false,
        }),
    }
}

/// When a cost is charged (`ACCRUE` fields, MSPDI `AccrueAt` and
/// `FixedCostAccrual`).
pub(crate) fn accrual(code: i64) -> Accrual {
    match code {
        1 => Accrual::Start,
        2 => Accrual::End,
        3 => Accrual::Prorated,
        raw => Accrual::Unknown(raw),
    }
}

/// The rate table of an assignment or of an MSPDI `Rate` row.
pub(crate) fn rate_table_id(code: i64) -> CostRateTableId {
    match code {
        0 => CostRateTableId::A,
        1 => CostRateTableId::B,
        2 => CostRateTableId::C,
        3 => CostRateTableId::D,
        4 => CostRateTableId::E,
        raw => CostRateTableId::Unknown(raw),
    }
}

/// What an assignment's rate scale code (`VARIABLE_RATE_UNITS`, MSPDI
/// `RateScale`) says. The codes are those of [`general_unit`]; only its time
/// units are a scale.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum RateScale {
    /// Code 0: a fixed quantity, or no material.
    Fixed,
    Per(Unit),
    Unknown,
}

pub(crate) fn rate_scale(code: i64) -> RateScale {
    match code {
        0 => RateScale::Fixed,
        1..=5 | 7 => RateScale::Per(general_unit(code as i16)),
        _ => RateScale::Unknown,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[allow(dead_code)]
pub(crate) enum Color {
    Rgb { red: u8, green: u8, blue: u8 },
    Automatic,
}

#[allow(dead_code)]
pub(crate) fn color(bytes: &[u8]) -> Option<Color> {
    let bytes = bytes.get(..4)?;
    Some(if bytes[3] == 0 {
        Color::Rgb {
            red: bytes[0],
            green: bytes[1],
            blue: bytes[2],
        }
    } else {
        Color::Automatic
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn scalar_sentinels_and_units_are_preserved() {
        assert_eq!(date(&u16::MAX.to_le_bytes()), None);
        assert_eq!(
            date(&0u16.to_le_bytes()).map(|value| value.to_string()),
            Some("1983-12-31T00:00:00".into())
        );
        assert_eq!(
            date(&1u16.to_le_bytes()).map(|value| value.to_string()),
            Some("1984-01-01T00:00:00".into())
        );
        assert_eq!(time_of_day(&14_410u16.to_le_bytes()), Some((0, 1, 0)));
        assert_eq!(duration(-1, 7), None);
        assert_eq!(
            duration(1, 0x28).unwrap().unit,
            Unit {
                base: BaseUnit::Days,
                elapsed: true
            }
        );
        assert_eq!(
            general_unit(13),
            Unit {
                base: BaseUnit::Years,
                elapsed: true
            }
        );
        let hours = Unit {
            base: BaseUnit::Hours,
            elapsed: false,
        };
        assert_eq!(rate_unit(2), RateUnit::Time(hours));
        assert_eq!(rate_unit(-1), RateUnit::Time(hours));
        assert_eq!(rate_unit(8), RateUnit::Flat);
        assert_eq!(
            rate_unit(9),
            RateUnit::Time(Unit {
                base: BaseUnit::Unknown(9),
                elapsed: false
            })
        );
        assert_eq!(
            color(&[1, 2, 3, 0]),
            Some(Color::Rgb {
                red: 1,
                green: 2,
                blue: 3
            })
        );
    }
}
