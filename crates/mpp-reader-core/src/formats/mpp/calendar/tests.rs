use super::*;
use crate::Severity;

mod default_week;
mod work_weeks;

fn day_record(default: u16, periods: &[(u16, u16)]) -> Vec<u8> {
    let mut record = vec![0; DAY_RECORD_WIDTH];
    record[0..2].copy_from_slice(&default.to_le_bytes());
    record[2..4].copy_from_slice(&(periods.len() as u16).to_le_bytes());
    for (index, &(start, length)) in periods.iter().enumerate() {
        let at = DAY_PERIOD_STARTS + index * 2;
        record[at..at + 2].copy_from_slice(&start.to_le_bytes());
        let at = DAY_PERIOD_DURATIONS + index * 4;
        record[at..at + 2].copy_from_slice(&length.to_le_bytes());
    }
    record
}

fn exception_record(selector: u16, parameters: [u8; 4], name: &str) -> Vec<u8> {
    let name: Vec<u8> = name
        .encode_utf16()
        .chain(std::iter::once(0))
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut record = vec![0; EXCEPTION_RECORD_WIDTH];
    record[0..2].copy_from_slice(&15_598u16.to_le_bytes());
    record[2..4].copy_from_slice(&15_599u16.to_le_bytes());
    record[4..6].copy_from_slice(&2u16.to_le_bytes());
    record[72..74].copy_from_slice(&selector.to_le_bytes());
    record[76..80].copy_from_slice(&parameters);
    record[88..92].copy_from_slice(&(name.len() as u32).to_le_bytes());
    record.extend_from_slice(&name);
    record.resize(EXCEPTION_RECORD_WIDTH + name.len().next_multiple_of(4), 0);
    record
}

fn exception_section(records: &[Vec<u8>]) -> Vec<u8> {
    let mut tail = vec![0; 4];
    tail[0..2].copy_from_slice(&(records.len() as u16).to_le_bytes());
    for record in records {
        tail.extend_from_slice(record);
    }
    tail
}

fn calendar(id: i32, base: Option<i32>, week: Vec<CalendarDay>) -> Calendar {
    Calendar {
        id: CalendarId(id),
        name: None,
        base: base.map(CalendarId),
        resource: None,
        guid: None,
        week,
        exceptions: Vec::new(),
        work_weeks: Vec::new(),
        extended: Extended::default(),
    }
}

#[test]
fn stored_days_separate_inheritance_from_non_working() {
    let mut definition = Vec::new();
    definition.extend(day_record(1, &[]));
    definition.extend(day_record(0, &[]));
    definition.extend(day_record(0, &[(4_800, 2_400)]));

    let week = stored_week(&definition);
    assert!(week[0].inherited && !week[0].working);
    assert!(!week[1].inherited && !week[1].working);
    assert!(!week[2].inherited && week[2].working);
    assert_eq!(week[2].periods.len(), 1);
    assert_eq!(week[2].periods[0].from.to_string(), "08:00:00");
    assert_eq!(week[2].periods[0].duration.as_minutes(), 240.0);
    assert_eq!(week[2].periods[0].to().to_string(), "12:00:00");
    // A definition shorter than seven records leaves the rest inheriting.
    assert!(week[6].inherited);
}

/// 08:00–12:00 then a second period from `second_start` (tenths of a minute)
/// on Friday; Monday keeps its own hours.
fn week_with_friday_second_period(second_start: u16) -> Vec<CalendarDay> {
    let mut definition = Vec::new();
    definition.extend(day_record(1, &[]));
    definition.extend(day_record(0, &[(4_200, 2_400)]));
    for _ in 0..3 {
        definition.extend(day_record(1, &[]));
    }
    definition.extend(day_record(0, &[(4_800, 2_400), (second_start, 600)]));
    definition.extend(day_record(1, &[]));
    stored_week(&definition)
}

#[test]
fn touching_or_overlapping_periods_discard_the_whole_week() {
    // 12:00 touches the 12:00 end; 11:30 overlaps it.
    for start in [7_200, 6_900] {
        let mut week = week_with_friday_second_period(start);
        assert!(discard_invalid_week(&mut week), "start {start}");
        assert!(week
            .iter()
            .all(|day| day.inherited && !day.working && day.periods.is_empty()));
    }
}

#[test]
fn separated_periods_keep_the_stored_week() {
    // 12:30 leaves a gap after 12:00.
    let mut week = week_with_friday_second_period(7_500);
    assert!(!discard_invalid_week(&mut week));
    assert!(!week[1].inherited && week[1].periods.len() == 1);
    assert_eq!(week[5].periods.len(), 2);
}

#[test]
fn a_period_crossing_midnight_wraps_its_finish_time() {
    let period = WorkPeriod {
        from: TimeOfDay::new(23, 0, 0),
        duration: Duration {
            raw: 900,
            unit: Unit {
                base: BaseUnit::Minutes,
                elapsed: false,
            },
            estimated: false,
        },
    };
    assert_eq!(period.to().to_string(), "00:30:00");
}

#[test]
fn inheritance_resolves_through_a_base_chain_and_survives_a_cycle() {
    let mut base = calendar(1, None, stored_week(&vec![0; WEEK_WIDTH]));
    base.week[1].periods = vec![WorkPeriod {
        from: TimeOfDay::new(9, 0, 0),
        duration: Duration {
            raw: 3_000,
            unit: Unit {
                base: BaseUnit::Minutes,
                elapsed: false,
            },
            estimated: false,
        },
    }];
    base.week[1].working = true;
    let derived = calendar(2, Some(1), stored_week(&vec![1; WEEK_WIDTH]));
    let mut calendars = vec![base, derived];
    resolve_inheritance(&mut calendars, &builtin_week());
    assert_eq!(calendars[1].week[1].periods.len(), 1);
    assert_eq!(calendars[1].week[1].periods[0].duration.as_minutes(), 300.0);
    assert!(calendars[1].week[1].inherited);

    let mut cycle = vec![
        calendar(1, Some(2), stored_week(&vec![1; WEEK_WIDTH])),
        calendar(2, Some(1), stored_week(&vec![1; WEEK_WIDTH])),
    ];
    resolve_inheritance(&mut cycle, &builtin_week());
    assert_eq!(cycle[0].week.len(), 7);
}

/// An all-inherited week with `day` defined as one period of `minutes`.
fn week_defining(day: usize, minutes: i64) -> Vec<CalendarDay> {
    let mut week = stored_week(&vec![1; WEEK_WIDTH]);
    week[day] = CalendarDay {
        weekday: week[day].weekday,
        inherited: false,
        working: true,
        periods: vec![WorkPeriod {
            from: TimeOfDay::new(9, 0, 0),
            duration: Duration {
                raw: minutes * 10,
                unit: Unit {
                    base: BaseUnit::Minutes,
                    elapsed: false,
                },
                estimated: false,
            },
        }],
    };
    week
}

#[test]
fn inheritance_in_a_cycle_takes_the_first_defined_day_around_it() {
    // 1 → 2 → 3 → 1, and 4 → 2 outside the cycle. Monday is defined only by
    // 3, Tuesday only by 1; Wednesday by none, so it is the root day.
    let mut calendars = vec![
        calendar(1, Some(2), week_defining(2, 120)),
        calendar(2, Some(3), stored_week(&vec![1; WEEK_WIDTH])),
        calendar(3, Some(1), week_defining(1, 60)),
        calendar(4, Some(2), stored_week(&vec![1; WEEK_WIDTH])),
    ];
    resolve_inheritance(&mut calendars, &builtin_week());
    let minutes = |calendar: &Calendar, day: usize| {
        calendar.week[day]
            .periods
            .iter()
            .map(|period| period.duration.as_minutes())
            .sum::<f64>()
    };
    for calendar in &calendars {
        assert_eq!(minutes(calendar, 1), 60.0, "Monday of {:?}", calendar.id);
        assert_eq!(minutes(calendar, 2), 120.0, "Tuesday of {:?}", calendar.id);
        assert_eq!(
            minutes(calendar, 3),
            480.0,
            "Wednesday of {:?}",
            calendar.id
        );
        assert!(!calendar.week[0].working);
    }
}

#[test]
fn a_long_base_chain_resolves_without_recursion() {
    // 1 → 2 → … → n; only the last calendar defines Monday. The recursive
    // resolution overflowed the stack and was cubic in the chain length.
    let length = 50_000;
    let mut calendars: Vec<Calendar> = (1..length)
        .map(|id| calendar(id, Some(id + 1), stored_week(&vec![1; WEEK_WIDTH])))
        .collect();
    calendars.push(calendar(length, None, week_defining(1, 60)));
    resolve_inheritance(&mut calendars, &builtin_week());
    assert_eq!(calendars[0].week[1].periods[0].duration.as_minutes(), 60.0);
    assert_eq!(calendars[0].week[2].periods.len(), 2);
}

#[test]
fn a_base_calendar_falls_back_to_the_built_in_week() {
    let mut calendars = vec![calendar(1, None, stored_week(&vec![1; WEEK_WIDTH]))];
    resolve_inheritance(&mut calendars, &builtin_week());
    let week = &calendars[0].week;
    assert!(!week[0].working && !week[6].working);
    assert!(week[1].working);
    assert_eq!(week[1].periods.len(), 2);
    assert_eq!(week[1].periods[0].from.to_string(), "08:00:00");
    assert_eq!(week[1].periods[1].from.to_string(), "13:00:00");
}

#[test]
fn exception_names_are_read_past_their_padded_area() {
    let records = [
        exception_record(1, [0; 4], "Company Holiday"),
        exception_record(7, [3, 0, 0, 0], "Every third day"),
    ];
    let mut target = Vec::new();
    let mut diagnostics = Diagnostics::default();
    let consumed = exceptions(&exception_section(&records), &mut target, &mut diagnostics);

    assert_eq!(consumed, 4 + records[0].len() + records[1].len());
    assert!(diagnostics.finish().is_empty());
    assert_eq!(target.len(), 2);
    assert_eq!(target[0].name.as_deref(), Some("Company Holiday"));
    assert_eq!(target[0].to.to_string(), "2026-09-15T00:00:00");
    assert_eq!(target[0].occurrences, Some(2));
    assert!(!target[0].working);
    assert_eq!(target[1].name.as_deref(), Some("Every third day"));
    assert_eq!(
        target[1].recurrence,
        Some(Recurrence::Daily { frequency: 3 })
    );
}

#[test]
fn a_truncated_exception_is_reported_rather_than_read_past() {
    let mut tail = exception_section(&[exception_record(1, [0; 4], "Holiday")]);
    tail.truncate(40);
    let mut target = Vec::new();
    let mut diagnostics = Diagnostics::default();
    exceptions(&tail, &mut target, &mut diagnostics);
    assert!(target.is_empty());
    assert_eq!(diagnostics.finish().len(), 1);
}

#[test]
fn every_recurrence_selector_decodes_to_its_semantic_form() {
    let cases: [(u16, [u8; 4], Recurrence); 7] = [
        (1, [0, 0, 0, 0], Recurrence::Daily { frequency: 1 }),
        (7, [5, 0, 0, 0], Recurrence::Daily { frequency: 5 }),
        (
            6,
            [0x2a, 0, 2, 0],
            Recurrence::Weekly {
                frequency: 2,
                weekdays: vec![Weekday::Monday, Weekday::Wednesday, Weekday::Friday],
            },
        ),
        (
            4,
            [15, 0, 3, 0],
            Recurrence::MonthlyDay {
                frequency: 3,
                day: 15,
            },
        ),
        (
            5,
            [1, 5, 2, 0],
            Recurrence::MonthlyPosition {
                frequency: 2,
                ordinal: 2,
                weekday: Weekday::Tuesday,
            },
        ),
        (
            2,
            [11, 25, 0, 0],
            Recurrence::YearlyDay { month: 12, day: 25 },
        ),
        (
            3,
            [10, 3, 6, 0],
            Recurrence::YearlyPosition {
                month: 11,
                ordinal: 4,
                weekday: Weekday::Wednesday,
            },
        ),
    ];
    for (selector, parameters, expected) in cases {
        let record = exception_record(selector, parameters, "x");
        assert_eq!(recurrence(&record), Some(expected), "selector {selector}");
    }

    let unusable = exception_record(5, [1, 0, 2, 0], "x");
    assert_eq!(
        recurrence(&unusable),
        Some(Recurrence::Unknown { selector: 5 })
    );
    let unlisted = exception_record(9, [0; 4], "x");
    assert_eq!(
        recurrence(&unlisted),
        Some(Recurrence::Unknown { selector: 9 })
    );
}

#[test]
fn the_project_2013_tuple_order_moves_the_calendar_identity() {
    let mut record = vec![0; TUPLE_WIDTH];
    record[0..4].copy_from_slice(&7i32.to_le_bytes());
    record[4..8].copy_from_slice(&3i32.to_le_bytes());
    record[8..12].copy_from_slice(&9i32.to_le_bytes());
    assert_eq!(tuple(&record, 14), (7, 3, 9));
    assert_eq!(tuple(&record, 15), (9, 7, 3));
}
