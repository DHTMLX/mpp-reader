//! MSPDI calendars on inline documents.

use mpp_reader::{
    read, Calendar, CalendarId, Decoded, DiagnosticCode, FieldKey, FormatId, Recurrence,
    ResourceId, Value, Weekday,
};

fn decode(body: &str) -> Decoded {
    let text = format!(r#"<Project xmlns="http://schemas.microsoft.com/project">{body}</Project>"#);
    read(text.as_bytes()).unwrap()
}

fn day(day_type: u8, times: &[(&str, &str)]) -> String {
    if times.is_empty() {
        return format!(
            "<WeekDay><DayType>{day_type}</DayType><DayWorking>0</DayWorking></WeekDay>"
        );
    }
    format!(
        "<WeekDay><DayType>{day_type}</DayType><DayWorking>1</DayWorking>{}</WeekDay>",
        working_times(times)
    )
}

fn working_times(times: &[(&str, &str)]) -> String {
    let times: String = times
        .iter()
        .map(|(from, to)| {
            format!("<WorkingTime><FromTime>{from}</FromTime><ToTime>{to}</ToTime></WorkingTime>")
        })
        .collect();
    format!("<WorkingTimes>{times}</WorkingTimes>")
}

fn calendar(uid: i32, base: i32, inner: &str) -> String {
    format!("<Calendar><UID>{uid}</UID><Name>C{uid}</Name><BaseCalendarUID>{base}</BaseCalendarUID>{inner}</Calendar>")
}

fn calendars(items: &[String]) -> String {
    format!("<Calendars>{}</Calendars>", items.concat())
}

fn get(decoded: &Decoded, id: i32) -> &Calendar {
    decoded.project.calendar(CalendarId(id)).unwrap()
}

/// `(inherited, minutes of working time)` per day, Sunday first.
fn summary(week: &[mpp_reader::CalendarDay]) -> Vec<(bool, f64)> {
    week.iter()
        .map(|day| {
            assert_eq!(day.working, !day.periods.is_empty());
            (
                day.inherited,
                day.periods
                    .iter()
                    .map(|period| period.duration.as_minutes())
                    .sum(),
            )
        })
        .collect()
}

const NINE_TO_FIVE: &[(&str, &str)] = &[("08:00:00", "12:00:00"), ("13:00:00", "17:00:00")];

fn standard() -> String {
    let week: String = (1..=7)
        .map(|day_type| {
            day(
                day_type,
                if (2..=6).contains(&day_type) {
                    NINE_TO_FIVE
                } else {
                    &[]
                },
            )
        })
        .collect();
    calendar(1, -1, &format!("<WeekDays>{week}</WeekDays>"))
}

#[test]
fn a_derived_calendar_inherits_the_days_it_does_not_list() {
    let derived = calendar(2, 1, &format!("<WeekDays>{}</WeekDays>", day(2, &[])));
    let decoded = decode(&calendars(&[standard(), derived]));
    let derived = get(&decoded, 2);
    assert_eq!(derived.base, Some(CalendarId(1)));
    assert_eq!(
        summary(&derived.week),
        [
            (true, 0.0),
            (false, 0.0),
            (true, 480.0),
            (true, 480.0),
            (true, 480.0),
            (true, 480.0),
            (true, 0.0)
        ]
    );
    assert!(get(&decoded, 1).week.iter().all(|day| !day.inherited));
    assert_eq!(get(&decoded, 1).base, None);
}

#[test]
fn a_day_missing_from_a_base_calendar_uses_the_built_in_week() {
    let week = format!(
        "<WeekDays>{}{}</WeekDays>",
        day(1, &[]),
        day(3, &[("09:00:00", "10:00:00")])
    );
    let decoded = decode(&calendars(&[calendar(1, -1, &week)]));
    let week = &get(&decoded, 1).week;
    assert_eq!(
        summary(week),
        [
            (false, 0.0),
            (true, 480.0),
            (false, 60.0),
            (true, 480.0),
            (true, 480.0),
            (true, 480.0),
            (true, 0.0)
        ]
    );
    let monday = get(&decoded, 1).day(Weekday::Monday).unwrap();
    assert_eq!(monday.periods[1].from.to_string(), "13:00:00");
}

#[test]
fn a_period_ending_at_or_before_its_start_ends_the_next_day() {
    let week = format!(
        "<WeekDays>{}{}</WeekDays>",
        day(1, &[("00:00:00", "00:00:00")]),
        day(2, &[("20:00:00", "04:00:00")])
    );
    let decoded = decode(&calendars(&[calendar(1, -1, &week)]));
    let calendar = get(&decoded, 1);
    let sunday = &calendar.day(Weekday::Sunday).unwrap().periods[0];
    assert_eq!(sunday.duration.raw, 14_400);
    assert_eq!(sunday.to().to_string(), "00:00:00");
    let monday = &calendar.day(Weekday::Monday).unwrap().periods[0];
    assert_eq!(monday.duration.as_minutes(), 480.0);
}

fn exception(kind: u8, pattern: &str) -> String {
    format!(
        "<Exception><TimePeriod><FromDate>2027-01-04T00:00:00</FromDate>\
         <ToDate>2027-02-22T23:59:00</ToDate></TimePeriod><Occurrences>8</Occurrences>\
         <Name>E{kind}</Name><Type>{kind}</Type>{pattern}<DayWorking>0</DayWorking></Exception>"
    )
}

#[test]
fn exceptions_take_dates_at_midnight_and_their_recurrence_from_type() {
    let exceptions = [
        exception(1, ""),
        exception(7, "<Period>3</Period>"),
        exception(6, "<Period>2</Period><DaysOfWeek>34</DaysOfWeek>"),
        exception(4, "<Period>1</Period><MonthDay>15</MonthDay>"),
        exception(
            5,
            "<Period>1</Period><MonthPosition>4</MonthPosition><MonthItem>4</MonthItem>",
        ),
        exception(2, "<Month>0</Month><MonthDay>1</MonthDay>"),
        exception(
            3,
            "<Month>11</Month><MonthPosition>0</MonthPosition><MonthItem>3</MonthItem>",
        ),
        exception(9, ""),
    ];
    let inner = format!("<Exceptions>{}</Exceptions>", exceptions.concat());
    let decoded = decode(&calendars(&[calendar(1, -1, &inner)]));
    let calendar = get(&decoded, 1);
    let first = &calendar.exceptions[0];
    assert_eq!(first.from.to_string(), "2027-01-04T00:00:00");
    assert_eq!(first.to.to_string(), "2027-02-22T00:00:00");
    assert_eq!((first.occurrences, first.working), (Some(8), false));
    let recurrences: Vec<_> = calendar
        .exceptions
        .iter()
        .map(|exception| exception.recurrence.clone().unwrap())
        .collect();
    assert_eq!(
        recurrences,
        [
            Recurrence::Daily { frequency: 1 },
            Recurrence::Daily { frequency: 3 },
            Recurrence::Weekly {
                frequency: 2,
                weekdays: vec![Weekday::Monday, Weekday::Friday]
            },
            Recurrence::MonthlyDay {
                frequency: 1,
                day: 15
            },
            Recurrence::MonthlyPosition {
                frequency: 1,
                ordinal: 5,
                weekday: Weekday::Monday
            },
            Recurrence::YearlyDay { month: 1, day: 1 },
            Recurrence::YearlyPosition {
                month: 12,
                ordinal: 1,
                weekday: Weekday::Sunday
            },
            Recurrence::Unknown { selector: 9 },
        ]
    );
    assert_eq!(decoded.diagnostics.len(), 1);
    assert_eq!(decoded.diagnostics[0].code, DiagnosticCode::UnknownValue);
}

#[test]
fn a_working_exception_keeps_its_periods() {
    let inner = format!(
        "<Exceptions><Exception><TimePeriod><FromDate>2027-01-18T00:00:00</FromDate>\
         <ToDate>2027-01-18T23:59:00</ToDate></TimePeriod><Type>1</Type>\
         <DayWorking>1</DayWorking>{}</Exception></Exceptions>",
        working_times(&[("08:00:00", "10:00:00")])
    );
    let decoded = decode(&calendars(&[calendar(1, -1, &inner)]));
    let exception = &get(&decoded, 1).exceptions[0];
    assert!(exception.working);
    assert_eq!(exception.periods[0].duration.as_minutes(), 120.0);
}

#[test]
fn legacy_day_type_zero_exceptions_are_read_only_without_exceptions() {
    let legacy = "<WeekDay><DayType>0</DayType><DayWorking>0</DayWorking><TimePeriod>\
                  <FromDate>2026-10-01T00:00:00</FromDate><ToDate>2026-10-02T23:59:00</ToDate>\
                  </TimePeriod></WeekDay>";
    let only_legacy = calendar(1, -1, &format!("<WeekDays>{legacy}</WeekDays>"));
    let decoded = decode(&calendars(&[only_legacy]));
    let exceptions = &get(&decoded, 1).exceptions;
    assert_eq!(exceptions.len(), 1);
    assert_eq!(exceptions[0].to.to_string(), "2026-10-02T00:00:00");
    assert_eq!(exceptions[0].occurrences, Some(2));
    assert!(get(&decoded, 1).week.iter().all(|day| day.inherited));

    let both = calendar(
        1,
        -1,
        &format!(
            "<WeekDays>{legacy}</WeekDays><Exceptions>{}</Exceptions>",
            exception(1, "")
        ),
    );
    let decoded = decode(&calendars(&[both]));
    let exceptions = &get(&decoded, 1).exceptions;
    assert_eq!(exceptions.len(), 1);
    assert_eq!(exceptions[0].name.as_deref(), Some("E1"));
}

#[test]
fn work_weeks_inherit_from_their_own_calendar() {
    let inner = format!(
        "<WorkWeeks><WorkWeek><TimePeriod><FromDate>2027-01-11T00:00:00</FromDate>\
         <ToDate>2027-01-24T23:59:00</ToDate></TimePeriod><Name>Crunch</Name>\
         <WeekDays>{}</WeekDays></WorkWeek></WorkWeeks>",
        day(2, &[("07:00:00", "19:00:00")])
    );
    let derived = calendar(2, 1, &inner);
    let decoded = decode(&calendars(&[standard(), derived]));
    let work_week = &get(&decoded, 2).work_weeks[0];
    assert_eq!(work_week.name.as_deref(), Some("Crunch"));
    assert_eq!(work_week.to.to_string(), "2027-01-24T00:00:00");
    assert_eq!(summary(&work_week.week)[1], (false, 720.0));
    assert_eq!(summary(&work_week.week)[2], (true, 480.0));
}

#[test]
fn a_repeated_calendar_uid_keeps_the_first() {
    let decoded = decode(&calendars(&[standard(), calendar(1, -1, "")]));
    assert_eq!(decoded.project.calendars.len(), 1);
    assert_eq!(decoded.diagnostics[0].code, DiagnosticCode::DuplicateKey);
}

fn resource(uid: i32, calendar: i32) -> String {
    format!("<Resource><UID>{uid}</UID><Name>R{uid}</Name><Type>1</Type><CalendarUID>{calendar}</CalendarUID></Resource>")
}

#[test]
fn the_project_calendar_must_name_a_base_calendar() {
    let resource_calendar = calendar(2, 1, "");
    let body = |uid: i32| {
        format!(
            "<CalendarUID>{uid}</CalendarUID>{}<Resources>{}</Resources>",
            calendars(&[standard(), resource_calendar.clone()]),
            resource(1, 2)
        )
    };
    assert_eq!(
        decode(&body(1)).project.properties.calendar,
        Some(CalendarId(1))
    );
    let key = FieldKey::Element {
        format: FormatId::Mspdi,
        name: "CalendarUID".into(),
    };
    for uid in [9, 2] {
        let decoded = decode(&body(uid));
        assert_eq!(decoded.project.properties.calendar, None);
        assert_eq!(decoded.diagnostics.len(), 1);
        assert_eq!(decoded.diagnostics[0].code, DiagnosticCode::UnknownValue);
        assert_eq!(decoded.diagnostics[0].field, Some(key.clone()));
        assert_eq!(
            decoded.project.properties.extended.get(&key),
            Some(&Value::Text(uid.to_string()))
        );
    }
    let none = decode(&body(-1));
    assert_eq!(none.project.properties.calendar, None);
    assert!(none.diagnostics.is_empty());
}

#[test]
fn a_calendar_belongs_to_the_first_resource_naming_it() {
    let body = format!(
        "{}<Resources>{}{}</Resources>",
        calendars(&[standard(), calendar(2, 1, "")]),
        resource(4, 2),
        resource(3, 2)
    );
    let decoded = decode(&body);
    assert_eq!(get(&decoded, 2).resource, Some(ResourceId(4)));
    assert_eq!(get(&decoded, 1).resource, None);
}

#[test]
fn a_resource_naming_a_base_calendar_leaves_it_a_base_and_project_calendar() {
    let body = format!(
        "<CalendarUID>1</CalendarUID>{}<Resources>{}</Resources>",
        calendars(&[standard()]),
        resource(1, 1)
    );
    let decoded = decode(&body);
    assert_eq!(get(&decoded, 1).resource, None);
    assert_eq!(decoded.project.properties.calendar, Some(CalendarId(1)));
    assert_eq!(decoded.project.resources[0].calendar, Some(CalendarId(1)));
    assert!(decoded.diagnostics.is_empty());
}

#[test]
fn a_base_uid_naming_itself_or_no_calendar_reads_as_a_base_calendar() {
    let body = format!(
        "<CalendarUID>2</CalendarUID>{}",
        calendars(&[standard(), calendar(2, 2, ""), calendar(3, 9, "")])
    );
    let decoded = decode(&body);
    assert_eq!(get(&decoded, 2).base, None);
    assert_eq!(get(&decoded, 3).base, None);
    assert_eq!(decoded.project.properties.calendar, Some(CalendarId(2)));
    let key = FieldKey::Element {
        format: FormatId::Mspdi,
        name: "BaseCalendarUID".into(),
    };
    // One aggregated diagnostic for both calendars.
    let reported: Vec<_> = decoded
        .diagnostics
        .iter()
        .map(|item| (item.code, item.field.clone(), item.occurrences))
        .collect();
    assert_eq!(
        reported,
        [(DiagnosticCode::UnknownValue, Some(key.clone()), 2)]
    );
    assert_eq!(
        get(&decoded, 3).extended.get(&key),
        Some(&Value::Text("9".into()))
    );
    // Both resolve like a base calendar: Monday from the built-in week.
    assert_eq!(summary(&get(&decoded, 3).week)[1], (true, 480.0));
}

#[test]
fn unreadable_working_times_work_weeks_and_legacy_exceptions_are_reported() {
    let week = format!(
        "<WeekDays>{}<WeekDay><DayType>0</DayType><DayWorking>0</DayWorking></WeekDay></WeekDays>",
        day(2, &[("8:00:00", "12:00:00"), ("13:00:00", "17:00:00")])
    );
    let work_week = "<WorkWeeks><WorkWeek><Name>No dates</Name><WeekDays>\
        <WeekDay><DayType>1</DayType><DayWorking>0</DayWorking></WeekDay>\
        </WeekDays></WorkWeek></WorkWeeks>";
    let decoded = decode(&calendars(&[calendar(
        1,
        -1,
        &format!("{week}{work_week}"),
    )]));
    let calendar = get(&decoded, 1);
    assert_eq!(summary(&calendar.week)[1], (false, 240.0));
    assert!(calendar.work_weeks.is_empty());
    assert!(calendar.exceptions.is_empty());
    let skipped: Vec<_> = decoded
        .diagnostics
        .iter()
        .map(|item| (item.code, item.stream.clone().unwrap_or_default()))
        .collect();
    assert_eq!(
        skipped,
        [
            (
                DiagnosticCode::RecordSkipped,
                "Project/Calendars/Calendar/WeekDays/WeekDay/WorkingTimes/WorkingTime".into()
            ),
            (
                DiagnosticCode::RecordSkipped,
                "Project/Calendars/Calendar/WeekDays/WeekDay".into()
            ),
            (
                DiagnosticCode::RecordSkipped,
                "Project/Calendars/Calendar/WorkWeeks/WorkWeek".into()
            ),
        ]
    );
}
