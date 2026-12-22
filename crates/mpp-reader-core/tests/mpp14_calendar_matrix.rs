//! Fixture 09, the calendar matrix: a Project 16.0
//! save of the generated MSPDI file. Expected values are mpp-reader's decode
//! reviewed against the generator's intent; no
//! Project-derived oracle exists yet. Recurrence `to` / `occurrences` values
//! are what the MPXJ-written import supplied and Project kept, except "Day 10
//! From 20th", which was re-confirmed in Project.

use mpp_reader::{
    read, Calendar, CalendarDay, CalendarId, Decoded, DiagnosticCode, EntityRef, Recurrence,
    ResourceId, Weekday,
};
use std::path::Path;

fn decode(file: &str) -> Decoded {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mpp14")
        .join(file);
    read(&std::fs::read(&path).unwrap_or_else(|_| panic!("read {}", path.display())))
        .unwrap_or_else(|error| panic!("decode {file}: {error}"))
}

fn matrix() -> Decoded {
    decode("09_calendar_matrix.mpp")
}

fn calendar(decoded: &Decoded, id: i32) -> &Calendar {
    decoded
        .project
        .calendar(CalendarId(id))
        .unwrap_or_else(|| panic!("calendar {id}"))
}

/// The stored shape of a week: `B` from base, `-` off, else the period count.
fn stored(week: &[CalendarDay]) -> String {
    week.iter()
        .map(|day| match (day.inherited, day.periods.len()) {
            (true, _) => 'B',
            (false, 0) => '-',
            (false, count) => char::from_digit(count as u32, 10).unwrap(),
        })
        .collect()
}

fn ranges(day: &CalendarDay) -> Vec<String> {
    day.periods
        .iter()
        .map(|period| format!("{}-{}", period.from, period.to()))
        .collect()
}

#[test]
fn base_and_resource_links_follow_the_generator() {
    let decoded = matrix();
    for id in 1..=16 {
        let calendar = calendar(&decoded, id);
        assert_eq!(calendar.base, None, "calendar {id}");
        assert_eq!(calendar.resource, None, "calendar {id}");
    }
    // R1–R7, then the two unnamed placeholder calendars Project adds.
    let derived = [
        (17, 1, 1, Some("Res Inherit")),
        (18, 5, 2, Some("Res Override")),
        (19, 3, 3, Some("Res Night")),
        (20, 2, 4, Some("Res Recurring")),
        (21, 11, 5, Some("Res Base WW")),
        (22, 6, 6, Some("Res Base Exc")),
        (23, 6, 7, Some("Res Layered")),
        (24, 1, 0, None),
        (25, 1, 8, None),
    ];
    for (id, base, resource, name) in derived {
        let calendar = calendar(&decoded, id);
        assert_eq!(calendar.base, Some(CalendarId(base)), "calendar {id}");
        assert_eq!(
            calendar.resource,
            Some(ResourceId(resource)),
            "calendar {id}"
        );
        assert_eq!(calendar.name.as_deref(), name, "calendar {id}");
    }
}

#[test]
fn from_base_flags_are_kept_as_stored() {
    let decoded = matrix();
    let week = |id| stored(&calendar(&decoded, id).week);
    assert_eq!(week(1), "BBBBBBB");
    assert_eq!(week(4), "BBBBBBB");
    // Project stores days equal to the built-in default as from base, even
    // where the generator wrote them explicitly.
    assert_eq!(week(6), "BBBBBBB");
    assert_eq!(week(16), "B-----B");
    assert_eq!(week(11), "B11111B");
}

#[test]
fn a_week_with_touching_ranges_is_read_as_from_base() {
    // C05 "Week Patterns" and C15 (its copy) store Friday 08:00–12:00 +
    // 12:00–13:00. Project 2016 refuses such ranges in its dialog and, on
    // load, ignores the whole stored week: it shows every day as "Use Project
    // default times" and schedules tasks on those calendars with the default
    // week (confirmed in Project, 2026-11-27).
    let decoded = matrix();
    for id in [5, 15] {
        assert_eq!(stored(&calendar(&decoded, id).week), "BBBBBBB", "{id}");
        assert_eq!(
            ranges(calendar(&decoded, id).day(Weekday::Monday).unwrap()),
            ["08:00:00-12:00:00", "13:00:00-17:00:00"]
        );
    }
    // One aggregated warning: first calendar, two hits.
    let skipped: Vec<_> = decoded
        .diagnostics
        .iter()
        .filter(|item| item.code == DiagnosticCode::RecordSkipped)
        .collect();
    assert_eq!(skipped.len(), 1);
    assert_eq!(skipped[0].entity, Some(EntityRef::Calendar(CalendarId(5))));
    assert_eq!(skipped[0].occurrences, 2);

    // "Res Override" keeps its own Monday; its from-base Saturday follows
    // C05's default week and is off, as Project shows it.
    let res_override = calendar(&decoded, 18);
    assert_eq!(stored(&res_override.week), "B2BBBBB");
    let saturday = res_override.day(Weekday::Saturday).unwrap();
    assert!(saturday.inherited && !saturday.working);
}

#[test]
fn day_periods_cover_a_full_day_and_a_midnight_end() {
    let decoded = matrix();
    let monday = calendar(&decoded, 3).day(Weekday::Monday).unwrap();
    assert_eq!(ranges(monday), ["23:00:00-00:00:00"]);
    assert_eq!(monday.periods[0].duration.as_minutes(), 60.0);
    assert_eq!(
        ranges(calendar(&decoded, 3).day(Weekday::Tuesday).unwrap()),
        [
            "00:00:00-03:00:00",
            "04:00:00-08:00:00",
            "23:00:00-00:00:00"
        ]
    );

    for day in &calendar(&decoded, 2).week {
        assert_eq!(ranges(day), ["00:00:00-00:00:00"]);
        assert_eq!(day.periods[0].duration.as_minutes(), 1_440.0);
    }
}

#[test]
fn every_recurrence_variant_decodes() {
    let decoded = matrix();
    let exception = |calendar_id, name: &str| {
        calendar(&decoded, calendar_id)
            .exceptions
            .iter()
            .find(|item| item.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("exception {name}"))
            .clone()
    };
    let check = |calendar_id, name: &str, from: &str, to: &str, count, recurrence| {
        let item = exception(calendar_id, name);
        assert_eq!(item.from.to_string()[..10], *from, "{name}");
        assert_eq!(item.to.to_string()[..10], *to, "{name}");
        assert_eq!(item.occurrences, Some(count), "{name}");
        assert_eq!(item.recurrence, Some(recurrence), "{name}");
    };
    use Recurrence::*;
    use Weekday::*;
    // Selector 1 and 7.
    check(
        7,
        "Daily Plain",
        "2027-01-11",
        "2027-01-13",
        3,
        Daily { frequency: 1 },
    );
    check(
        7,
        "Every 3 Days x4",
        "2027-02-01",
        "2027-02-10",
        4,
        Daily { frequency: 3 },
    );
    check(
        7,
        "Daily 999",
        "2030-01-01",
        "2032-09-25",
        999,
        Daily { frequency: 1 },
    );
    // Selector 6.
    check(
        8,
        "Biweekly MWF",
        "2027-03-01",
        "2027-04-30",
        15,
        Weekly {
            frequency: 2,
            weekdays: vec![Monday, Wednesday, Friday],
        },
    );
    check(
        8,
        "Biweekly Sun Wed",
        "2027-08-15",
        "2027-09-15",
        6,
        Weekly {
            frequency: 2,
            weekdays: vec![Sunday, Wednesday],
        },
    );
    // Selectors 4 and 5, with ordinal 5 for "last".
    check(
        9,
        "Day 1 Quarterly",
        "2030-01-01",
        "2030-10-01",
        4,
        MonthlyDay {
            frequency: 3,
            day: 1,
        },
    );
    check(
        9,
        "Last Friday 2m",
        "2028-01-01",
        "2028-11-24",
        6,
        MonthlyPosition {
            frequency: 2,
            ordinal: 5,
            weekday: Friday,
        },
    );
    // The entered start, not the first occurrence; re-confirmed in Project.
    check(
        9,
        "Day 10 From 20th",
        "2034-01-20",
        "2034-07-10",
        3,
        MonthlyDay {
            frequency: 2,
            day: 10,
        },
    );
    // Selectors 2 and 3, with 1-based months.
    check(
        10,
        "Feb 29",
        "2028-02-29",
        "2032-02-29",
        5,
        YearlyDay { month: 2, day: 29 },
    );
    check(
        10,
        "Last Monday May",
        "2027-01-01",
        "2031-05-26",
        5,
        YearlyPosition {
            month: 5,
            ordinal: 5,
            weekday: Monday,
        },
    );
    check(
        10,
        "First Sunday Jan",
        "2027-01-01",
        "2031-01-05",
        5,
        YearlyPosition {
            month: 1,
            ordinal: 1,
            weekday: Sunday,
        },
    );
    let working = exception(9, "Fourth Sunday");
    assert!(working.working);
    assert_eq!(working.periods.len(), 1);
}

#[test]
fn work_weeks_keep_names_dates_and_from_base_days() {
    let decoded = matrix();
    let weeks = &calendar(&decoded, 11).work_weeks;
    let summary: Vec<_> = weeks
        .iter()
        .map(|week| {
            (
                week.name.clone().unwrap_or_default(),
                week.from.to_string()[..10].to_owned(),
                week.to.to_string()[..10].to_owned(),
                stored(&week.week),
            )
        })
        .collect();
    let expected = [
        ("Crunch", "2027-01-11", "2027-01-24", "B111111"),
        ("One Day", "2027-02-03", "2027-02-03", "BBB1BBB"),
        ("March", "2027-03-01", "2027-03-31", "B1111BB"),
        ("April All Base", "2027-04-01", "2027-04-30", "BBBBBBB"),
        ("Summer", "2027-06-01", "2027-08-31", "BBBBB-B"),
        ("Неделя 2030 ✓", "2030-01-07", "2030-01-20", "BB5BBBB"),
    ];
    assert_eq!(summary.len(), expected.len());
    for (actual, expected) in summary.iter().zip(expected) {
        assert_eq!(
            (
                actual.0.as_str(),
                actual.1.as_str(),
                actual.2.as_str(),
                actual.3.as_str()
            ),
            expected
        );
    }
    // A from-base work-week day resolves against its own calendar's week.
    assert_eq!(
        ranges(
            weeks[1]
                .week
                .iter()
                .find(|day| day.weekday == Weekday::Monday)
                .unwrap()
        ),
        ["09:00:00-17:00:00"]
    );
    assert_eq!(
        stored(&calendar(&decoded, 16).work_weeks[0].week),
        "B11111B"
    );
}

#[test]
fn names_and_date_limits_survive() {
    let decoded = matrix();
    let simple = calendar(&decoded, 6);
    assert_eq!(simple.exceptions.len(), 14);
    let names: Vec<_> = simple
        .exceptions
        .iter()
        .map(|item| item.name.as_deref())
        .collect();
    assert!(names.contains(&Some("Праздник 🎉")));
    assert!(names.contains(&Some("A")));
    assert!(names.contains(&Some("ABCD")));
    assert_eq!(names.iter().filter(|name| name.is_none()).count(), 1);
    assert_eq!(simple.exceptions[0].from.to_string(), "1984-01-01T00:00:00");
    assert_eq!(
        simple.exceptions.last().unwrap().to.to_string(),
        "2149-12-31T00:00:00"
    );
    assert_eq!(
        calendar(&decoded, 15).name.as_deref(),
        Some("Копия Week Patterns — длинное имя ünïcödé ✓ 0123456")
    );
    assert_eq!(calendar(&decoded, 13).exceptions.len(), 300);
}

#[test]
fn calendars_decode_without_layout_or_count_warnings() {
    for file in [
        "01_manual_basic.mpp",
        "04_resources.mpp",
        "06_calendars.mpp",
        "08_advanced_compatibility.mpp",
        "09_calendar_matrix.mpp",
    ] {
        let decoded = decode(file);
        assert!(
            !decoded.diagnostics.iter().any(|item| {
                matches!(
                    item.code,
                    DiagnosticCode::CountMismatch | DiagnosticCode::UnverifiedLayout
                ) && item
                    .stream
                    .as_deref()
                    .is_some_and(|stream| stream.contains("TBkndCal"))
            }),
            "{file}"
        );
    }
}
