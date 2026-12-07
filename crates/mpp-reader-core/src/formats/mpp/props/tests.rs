use super::*;
use crate::domain::CalendarId;

const NAME_KEY: u32 = 37_748_750;
const WEEK_START_KEY: u32 = 37_748_773;
const SCHEDULE_FROM_KEY: u32 = 37_748_740;
const HONOR_CONSTRAINTS_KEY: u32 = 37_748_794;
const DEFAULT_TASK_TYPE_KEY: u32 = 37_748_785;

fn short(key: u32, value: i16) -> (u32, Vec<u8>) {
    (key, value.to_le_bytes().to_vec())
}

fn props(entries: &[(u32, Vec<u8>)]) -> Props {
    let mut bytes = vec![0; 16];
    for (key, value) in entries {
        bytes.extend((value.len() as u32).to_le_bytes());
        bytes.extend(key.to_le_bytes());
        bytes.extend([0; 4]);
        bytes.extend(value);
        if value.len() % 2 == 1 {
            bytes.push(0);
        }
    }
    Props::parse(&bytes).unwrap()
}

fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

fn base(id: i32, name: &str) -> Calendar {
    Calendar {
        id: CalendarId(id),
        name: Some(name.into()),
        base: None,
        resource: None,
        guid: None,
        week: Vec::new(),
        exceptions: Vec::new(),
        work_weeks: Vec::new(),
        extended: Extended::default(),
    }
}

fn decode(props: &Props, calendars: &[Calendar]) -> (ProjectProperties, Vec<Diagnostic>) {
    let mut target = ProjectProperties::default();
    let mut diagnostics = Diagnostics::default();
    populate_project(props, &mut target, true, &mut diagnostics);
    resolve_project_calendar(props, calendars, &mut target, &mut diagnostics);
    (target, diagnostics.finish())
}

#[test]
fn a_resolved_calendar_and_week_start_leave_extended() {
    let bag = props(&[
        (NAME_KEY, utf16("Office")),
        (WEEK_START_KEY, 1u16.to_le_bytes().to_vec()),
    ]);
    let (target, diagnostics) = decode(&bag, &[base(1, "Standard"), base(3, "Office")]);
    assert_eq!(target.calendar, Some(CalendarId(3)));
    assert_eq!(target.week_start, Some(Weekday::Monday));
    assert!(target.extended.is_empty());
    assert!(diagnostics.is_empty());
}

#[test]
fn unresolved_values_stay_in_extended_with_a_warning() {
    let bag = props(&[
        (NAME_KEY, utf16("Missing")),
        (WEEK_START_KEY, 7u16.to_le_bytes().to_vec()),
    ]);
    let (target, diagnostics) = decode(&bag, &[base(1, "Standard")]);
    assert_eq!(target.calendar, None);
    assert_eq!(target.week_start, None);
    assert!(target.extended.get(&native(NAME_KEY)).is_some());
    assert!(target.extended.get(&native(WEEK_START_KEY)).is_some());
    assert_eq!(diagnostics.len(), 2);
    assert!(diagnostics.iter().all(
        |item| item.severity == Severity::Warning && item.code == DiagnosticCode::UnknownValue
    ));

    let (target, diagnostics) = decode(&bag, &[base(1, "Missing"), base(2, "Missing")]);
    assert_eq!(target.calendar, None);
    assert!(diagnostics
        .iter()
        .any(|item| item.message.contains("several")));
}

#[test]
fn a_resource_calendar_without_a_base_is_never_the_project_calendar() {
    let bag = props(&[(NAME_KEY, utf16("Office"))]);
    let mut resource = base(4, "Office");
    resource.resource = Some(crate::domain::ResourceId(1));
    let (target, diagnostics) = decode(&bag, &[base(3, "Office"), resource.clone()]);
    assert_eq!(target.calendar, Some(CalendarId(3)));
    assert!(diagnostics.is_empty());

    let (target, _) = decode(&bag, &[resource]);
    assert_eq!(target.calendar, None);
}

#[test]
fn scheduling_properties_use_their_public_semantics() {
    let bag = props(&[
        short(SCHEDULE_FROM_KEY, 1),
        short(HONOR_CONSTRAINTS_KEY, 0),
        short(DEFAULT_TASK_TYPE_KEY, 1),
    ]);
    let (target, diagnostics) = decode(&bag, &[]);
    assert_eq!(target.schedule_from, Some(ScheduleFrom::Start));
    assert_eq!(target.honor_constraints, Some(true));
    assert_eq!(target.default_task_type, Some(TaskType::FixedDuration));
    assert!(target.extended.is_empty());
    assert!(diagnostics.is_empty());

    let bag = props(&[
        short(SCHEDULE_FROM_KEY, 0),
        short(HONOR_CONSTRAINTS_KEY, 1),
        short(DEFAULT_TASK_TYPE_KEY, 2),
    ]);
    let (target, _) = decode(&bag, &[]);
    assert_eq!(target.schedule_from, Some(ScheduleFrom::Finish));
    assert_eq!(target.honor_constraints, Some(false));
    assert_eq!(target.default_task_type, Some(TaskType::FixedWork));
}

#[test]
fn unknown_scheduling_codes_are_kept_raw_with_a_warning() {
    let bag = props(&[short(SCHEDULE_FROM_KEY, 5), short(DEFAULT_TASK_TYPE_KEY, 9)]);
    let (target, diagnostics) = decode(&bag, &[]);
    assert_eq!(target.schedule_from, Some(ScheduleFrom::Unknown(5)));
    assert_eq!(target.default_task_type, Some(TaskType::Unknown(9)));
    assert_eq!(target.honor_constraints, None);
    assert!(target.extended.is_empty());
    let fields: Vec<_> = diagnostics
        .iter()
        .filter(|item| item.code == DiagnosticCode::UnknownValue)
        .map(|item| item.field.clone())
        .collect();
    assert_eq!(
        fields,
        vec![
            Some(native(SCHEDULE_FROM_KEY)),
            Some(native(DEFAULT_TASK_TYPE_KEY))
        ]
    );
}
