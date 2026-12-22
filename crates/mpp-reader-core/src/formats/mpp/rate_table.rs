//! Cost-rate table payloads (§9.1).

use super::scalars;
use crate::domain::{Cost, CostRate, CostRateTableId, Rate};

const HEADER_WIDTH: usize = 16;
const ROW_WIDTH: usize = 44;

/// The resource fields holding the tables, A first.
pub(super) const FIELDS: [(&str, CostRateTableId); 5] = [
    ("COST_RATE_A", CostRateTableId::A),
    ("COST_RATE_B", CostRateTableId::B),
    ("COST_RATE_C", CostRateTableId::C),
    ("COST_RATE_D", CostRateTableId::D),
    ("COST_RATE_E", CostRateTableId::E),
];

/// The declared rows of a table; `None` when it declares none or more than the
/// payload holds. Bytes after them are stale, not damage: Project 2010 and
/// 2013 leave some.
///
/// Every row stores all three prices; one is `None` only when it is not finite.
///
/// A row stores only its end, and the next row starts there. The last row's
/// end is a far-future date that says nothing, so it is not read.
pub(super) fn rates(payload: &[u8]) -> Option<Vec<CostRate>> {
    let count = usize::from(scalars::u16(payload)?);
    let rows = payload.get(HEADER_WIDTH..HEADER_WIDTH + ROW_WIDTH * count)?;
    let mut from = None;
    let mut rates = Vec::with_capacity(count);
    for index in 0..count {
        let row = &rows[index * ROW_WIDTH..][..ROW_WIDTH];
        rates.push(CostRate {
            from,
            standard_rate: rate(row),
            overtime_rate: rate(&row[16..]),
            cost_per_use: scalars::f64(&row[32..]).map(|raw| Cost { raw }),
        });
        from = scalars::absolute_timestamp(&row[40..]);
    }
    (!rates.is_empty()).then_some(rates)
}

fn rate(bytes: &[u8]) -> Option<Rate> {
    Some(Rate {
        raw: scalars::f64(bytes)?,
        unit: scalars::rate_unit(scalars::i16(&bytes[8..])?),
    })
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;
    use crate::domain::RateUnit;

    /// 2027-01-05T23:59:00 in absolute tenths of a minute.
    const LATE: i32 = 226_252_790;
    /// The last row's end in Project 16.0 (2149-12-31T23:59:06), and in
    /// Project 2010 and 2013 (2049).
    const LAST_ENDS: [i32; 2] = [873_100_791, 873_100_791 - 36_524 * 14_400];

    /// A payload of `count` declared rows and the given stored ones:
    /// standard rate per hour, overtime rate per hour, cost per use, end.
    pub(in super::super) fn payload(count: u16, rows: &[(f64, f64, f64, i32)]) -> Vec<u8> {
        let mut bytes = vec![0; HEADER_WIDTH];
        bytes[..2].copy_from_slice(&count.to_le_bytes());
        for (standard, overtime, per_use, end) in rows {
            let mut row = [0; ROW_WIDTH];
            row[..8].copy_from_slice(&standard.to_le_bytes());
            row[8..10].copy_from_slice(&2i16.to_le_bytes());
            row[16..24].copy_from_slice(&overtime.to_le_bytes());
            row[24..26].copy_from_slice(&8i16.to_le_bytes());
            row[32..40].copy_from_slice(&per_use.to_le_bytes());
            row[40..].copy_from_slice(&end.to_le_bytes());
            bytes.extend(row);
        }
        bytes
    }

    #[test]
    fn stale_bytes_after_the_declared_row_are_ignored() {
        let mut bytes = payload(1, &[(50.0, 75.0, 1_500.0, LAST_ENDS[1])]);
        bytes.extend([0xAB; 40]);
        let rates = rates(&bytes).unwrap();
        assert_eq!(rates.len(), 1);
        assert_eq!(rates[0].from, None);
        let standard = rates[0].standard_rate.unwrap();
        assert_eq!((standard.raw, standard.unit), (50.0, scalars::rate_unit(2)));
        let overtime = rates[0].overtime_rate.unwrap();
        assert_eq!((overtime.raw, overtime.unit), (75.0, RateUnit::Flat));
        assert_eq!(rates[0].cost_per_use.unwrap().as_major_units(), 15.0);
    }

    #[test]
    fn a_row_starts_at_the_previous_stored_end() {
        for (last, year) in LAST_ENDS.into_iter().zip(["2149", "2049"]) {
            let end = scalars::absolute_timestamp(&last.to_le_bytes()).unwrap();
            assert_eq!(end.to_string(), format!("{year}-12-31T23:59:06"));
            let bytes = payload(2, &[(50.0, 0.0, 0.0, LATE), (60.0, 0.0, 0.0, last)]);
            let rates = rates(&bytes).unwrap();
            let from: Vec<_> = rates
                .iter()
                .map(|row| row.from.map(|from| from.to_string()))
                .collect();
            assert_eq!(from, [None, Some("2027-01-05T23:59:00".to_owned())]);
            assert_eq!(rates[1].standard_rate.unwrap().raw, 60.0);
        }
    }

    #[test]
    fn a_count_the_payload_does_not_back_gives_no_table() {
        let row = (50.0, 0.0, 0.0, LAST_ENDS[0]);
        assert_eq!(rates(&payload(0, &[row])), None);
        assert_eq!(rates(&payload(2, &[row])), None);
        assert_eq!(rates(&payload(u16::MAX, &[row])), None);
        assert_eq!(rates(&payload(1, &[row])[..59]), None);
        assert_eq!(rates(&[1]), None);
        assert_eq!(rates(&[]), None);
    }
}
