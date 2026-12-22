//! MSPDI resources and assignments on inline documents.

use mpp_reader::{
    read, AssignmentId, BaseUnit, CalendarId, Decoded, DiagnosticCode, EntityRef, FieldKey,
    FormatId, RateUnit, ResourceId, ResourceKind, Severity, Value,
};
use std::path::PathBuf;

fn decode(body: &str) -> Decoded {
    let text = format!(r#"<Project xmlns="http://schemas.microsoft.com/project">{body}</Project>"#);
    read(text.as_bytes()).unwrap()
}

const CALENDARS: &str = "<Calendars><Calendar><UID>1</UID><Name>Standard</Name>\
    <BaseCalendarUID>-1</BaseCalendarUID></Calendar><Calendar><UID>2</UID>\
    <BaseCalendarUID>1</BaseCalendarUID></Calendar></Calendars>";

fn resources(items: &[&str]) -> String {
    let items: String = items
        .iter()
        .map(|item| format!("<Resource>{item}</Resource>"))
        .collect();
    format!("{CALENDARS}<Resources>{items}</Resources>")
}

#[test]
fn the_placeholder_resource_is_dropped_silently() {
    let decoded = decode(&resources(&[
        "<UID>0</UID><Type>1</Type><CalendarUID>-1</CalendarUID>",
        "<UID>1</UID><Name>Alice</Name>",
    ]));
    let ids: Vec<i32> = decoded
        .project
        .resources
        .iter()
        .map(|item| item.id.0)
        .collect();
    assert_eq!(ids, [1]);
    assert!(decoded.diagnostics.is_empty());
}

#[test]
fn kind_comes_from_is_cost_resource_before_type() {
    let decoded = decode(&resources(&[
        "<UID>1</UID><Name>W</Name><Type>1</Type><IsCostResource>0</IsCostResource>",
        "<UID>2</UID><Name>M</Name><Type>0</Type><IsCostResource>0</IsCostResource>",
        "<UID>3</UID><Name>C</Name><Type>0</Type><IsCostResource>1</IsCostResource>",
    ]));
    let kinds: Vec<_> = decoded
        .project
        .resources
        .iter()
        .map(|item| item.kind)
        .collect();
    assert_eq!(
        kinds,
        [
            Some(ResourceKind::Work),
            Some(ResourceKind::Material),
            Some(ResourceKind::Cost)
        ]
    );
}

#[test]
fn a_calendar_uid_that_names_no_calendar_is_absent() {
    let decoded = decode(&resources(&[
        "<UID>1</UID><Name>A</Name><CalendarUID>9</CalendarUID>",
        "<UID>2</UID><Name>B</Name><CalendarUID>2</CalendarUID>",
        "<UID>3</UID><Name>C</Name><CalendarUID>2</CalendarUID>",
    ]));
    let resources = &decoded.project.resources;
    assert_eq!(resources[0].calendar, None);
    assert_eq!(
        resources[0].extended.get(&FieldKey::Element {
            format: FormatId::Mspdi,
            name: "CalendarUID".into()
        }),
        Some(&Value::Text("9".into()))
    );
    let diagnostic = &decoded.diagnostics[0];
    assert_eq!(
        (diagnostic.severity, diagnostic.code),
        (Severity::Warning, DiagnosticCode::UnknownValue)
    );
    assert_eq!(diagnostic.entity, Some(EntityRef::Resource(ResourceId(1))));
    assert_eq!(resources[1].calendar, Some(CalendarId(2)));
    let calendar = decoded.project.calendar(CalendarId(2)).unwrap();
    assert_eq!(calendar.resource, Some(ResourceId(2)));
}

#[test]
fn rates_units_and_costs_use_domain_scales() {
    let decoded = decode(&resources(&[
        "<UID>1</UID><Name>Bob</Name><Type>1</Type><MaxUnits>0.50</MaxUnits>\
         <StandardRate>40</StandardRate><StandardRateFormat>3</StandardRateFormat>\
         <CostPerUse>1250</CostPerUse><AccrueAt>3</AccrueAt><Work>PT92H0M0S</Work>\
         <Cost>368000</Cost><Notes>Part time</Notes>",
        "<UID>2</UID><Name>Cement</Name><Type>0</Type><StandardRate>3</StandardRate>\
         <StandardRateFormat>8</StandardRateFormat>",
    ]));
    let bob = &decoded.project.resources[0];
    assert_eq!(bob.max_units.unwrap().as_percent(), 50.0);
    let rate = bob.standard_rate.unwrap();
    assert_eq!(rate.amount(), 40.0);
    assert!(matches!(rate.unit, RateUnit::Time(unit) if unit.base == BaseUnit::Days));
    assert_eq!(bob.cost_per_use.unwrap().as_major_units(), 12.5);
    assert_eq!(bob.work.unwrap().as_hours(), 92.0);
    assert_eq!(bob.cost.unwrap().as_major_units(), 3_680.0);
    let notes = bob.notes.as_ref().unwrap();
    assert_eq!(
        (notes.text.as_deref(), notes.raw.as_slice()),
        (Some("Part time"), b"Part time".as_slice())
    );
    let cement = &decoded.project.resources[1];
    assert_eq!(cement.standard_rate.unwrap().unit, RateUnit::Flat);
    assert!(decoded.diagnostics.is_empty());
}

fn project(assignments: &[&str]) -> String {
    let assignments: String = assignments
        .iter()
        .map(|item| format!("<Assignment>{item}</Assignment>"))
        .collect();
    format!(
        "{}<Tasks><Task><UID>1</UID></Task><Task><UID>2</UID></Task></Tasks>\
         <Assignments>{assignments}</Assignments>",
        resources(&["<UID>1</UID><Name>A</Name><Type>1</Type>"])
    )
}

#[test]
fn assignment_rules_apply_in_order() {
    let decoded = decode(&project(&[
        "<UID>1</UID><TaskUID>1</TaskUID><ResourceUID>-65535</ResourceUID>",
        "<UID>2</UID><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID><Units>0.25</Units>\
         <Work>PT10H0M0S</Work><ActualWork>PT1H40M0S</ActualWork><Delay>9600</Delay>\
         <LevelingDelay>0</LevelingDelay><LevelingDelayFormat>7</LevelingDelayFormat>\
         <Notes>Check in daily</Notes>",
        "<UID>2</UID><TaskUID>2</TaskUID><ResourceUID>1</ResourceUID>",
        "<UID>3</UID><TaskUID>9</TaskUID><ResourceUID>1</ResourceUID>",
        "<UID>4</UID><TaskUID>2</TaskUID><ResourceUID>9</ResourceUID>",
        "<UID>5</UID><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID>",
        "<UID>6</UID><TaskUID>2</TaskUID><ResourceUID>1</ResourceUID>",
    ]));
    let ids: Vec<i32> = decoded
        .project
        .assignments
        .iter()
        .map(|item| item.id.0)
        .collect();
    assert_eq!(ids, [2, 6]);
    let outcomes: Vec<_> = decoded
        .diagnostics
        .iter()
        .map(|item| (item.code, item.entity.clone()))
        .collect();
    let assignment = |id| Some(EntityRef::Assignment(AssignmentId(id)));
    assert_eq!(
        outcomes,
        [
            (DiagnosticCode::DuplicateKey, assignment(2)),
            (DiagnosticCode::RecordSkipped, assignment(3)),
            (DiagnosticCode::RecordSkipped, assignment(4)),
            (DiagnosticCode::RecordSkipped, assignment(5)),
        ]
    );
    let kept = &decoded.project.assignments[0];
    assert_eq!(kept.units.unwrap().as_percent(), 25.0);
    assert_eq!(kept.work.unwrap().as_hours(), 10.0);
    assert_eq!(kept.actual_work.unwrap().raw, 100_000.0);
    let delay = kept.delay.unwrap();
    assert_eq!((delay.raw, delay.unit.base), (9_600, BaseUnit::Days));
    assert_eq!(kept.leveling_delay.unwrap().unit.base, BaseUnit::Days);
    assert_eq!(
        kept.notes.as_ref().and_then(|notes| notes.text.as_deref()),
        Some("Check in daily")
    );
}

#[test]
fn null_resource_assignments_of_fixture_01_read_without_diagnostics() {
    let path =
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mpp14/01_manual_basic.xml");
    let decoded = read(&std::fs::read(path).unwrap()).unwrap();
    assert!(decoded.project.assignments.is_empty());
    assert!(decoded.diagnostics.iter().all(|item| !item
        .stream
        .as_deref()
        .unwrap_or_default()
        .contains("Assignment")));
}
