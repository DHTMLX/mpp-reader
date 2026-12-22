use super::*;

const DEFAULT_WEEK_KEY: u32 = 37_753_736;

/// A Russian-locale project default week: Monday–Friday 09:00–13:00 and
/// 14:00–18:00, as `DemoProject.mpp` stores it.
fn locale_week() -> Vec<u8> {
    let mut week = Vec::new();
    week.extend(day_record(0, &[]));
    for _ in 0..5 {
        week.extend(day_record(0, &[(5_400, 2_400), (8_400, 2_400)]));
    }
    week.extend(day_record(0, &[]));
    week
}

fn props_with(value: Option<Vec<u8>>) -> Props {
    let mut bytes = vec![0; 16];
    if let Some(value) = value {
        bytes.extend((value.len() as u32).to_le_bytes());
        bytes.extend(DEFAULT_WEEK_KEY.to_le_bytes());
        bytes.extend([0; 4]);
        bytes.extend(value);
    }
    Props::parse(&bytes).unwrap()
}

fn starts(day: &CalendarDay) -> Vec<String> {
    day.periods
        .iter()
        .map(|period| period.from.to_string())
        .collect()
}

#[test]
fn inherited_base_days_resolve_to_the_stored_project_default_week() {
    let mut diagnostics = Diagnostics::default();
    let root = project_default_week(&props_with(Some(locale_week())), &mut diagnostics);
    let mut calendars = vec![
        calendar(1, None, stored_week(&vec![1; WEEK_WIDTH])),
        calendar(2, Some(1), stored_week(&vec![1; WEEK_WIDTH])),
    ];
    resolve_inheritance(&mut calendars, &root);
    for calendar in &calendars {
        let monday = &calendar.week[1];
        assert!(monday.inherited && monday.working);
        assert_eq!(starts(monday), ["09:00:00", "14:00:00"]);
        assert!(!calendar.week[0].working && !calendar.week[6].working);
    }
    assert!(diagnostics.finish().is_empty());
}

#[test]
fn an_absent_project_default_week_is_the_built_in_week_without_a_warning() {
    let mut diagnostics = Diagnostics::default();
    let root = project_default_week(&props_with(None), &mut diagnostics);
    assert_eq!(root, builtin_week());
    assert!(diagnostics.finish().is_empty());
}

#[test]
fn an_unusable_project_default_week_falls_back_with_a_warning() {
    let short = locale_week()[..WEEK_WIDTH - 1].to_vec();
    let mut touching = locale_week();
    // Monday's second period starts at 13:00, where the first one ends.
    touching[DAY_RECORD_WIDTH + DAY_PERIOD_STARTS + 2..][..2]
        .copy_from_slice(&7_800u16.to_le_bytes());
    for (value, code) in [
        (short, DiagnosticCode::RecordTruncated),
        (touching, DiagnosticCode::RecordSkipped),
    ] {
        let mut diagnostics = Diagnostics::default();
        let root = project_default_week(&props_with(Some(value)), &mut diagnostics);
        assert_eq!(root, builtin_week(), "{code:?}");
        let diagnostics = diagnostics.finish();
        assert_eq!(diagnostics.len(), 1);
        assert_eq!(diagnostics[0].code, code);
        assert_eq!(diagnostics[0].severity, Severity::Warning);
    }
}

#[test]
fn a_default_flagged_day_in_the_project_week_takes_the_built_in_day() {
    let mut value = locale_week();
    value[DAY_RECORD_WIDTH..2 * DAY_RECORD_WIDTH].copy_from_slice(&day_record(1, &[]));
    let mut diagnostics = Diagnostics::default();
    let root = project_default_week(&props_with(Some(value)), &mut diagnostics);
    assert_eq!(starts(&root[1]), ["08:00:00", "13:00:00"]);
    assert_eq!(starts(&root[2]), ["09:00:00", "14:00:00"]);
    let diagnostics = diagnostics.finish();
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].code, DiagnosticCode::UnknownValue);
}
