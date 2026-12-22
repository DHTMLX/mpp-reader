//! MSPDI custom fields: the `ExtendedAttributes` catalog and entity values.

use mpp_reader::{
    read_with_options, AssignmentId, BaseUnit, CustomKind, CustomSlot, Decoded, DiagnosticCode,
    FieldKey, FormatId, ReadOptions, ResourceId, TaskId, Value,
};

const TASK_TEXT1: u32 = 0x0B40_0033;
const TASK_NUMBER1: u32 = 0x0B40_0057;
const TASK_COST1: u32 = 0x0B40_006A;
const TASK_DURATION1: u32 = 0x0B40_0067;
const TASK_DATE1: u32 = 0x0B40_0109;
/// Not in the MPP registry; resolved through the definition's `FieldName`.
const TASK_FLAG1: u32 = 0x0B40_0048;
/// An enterprise field ID the registry does not describe.
const TASK_ENTERPRISE: u32 = 0x0B40_8001;
const RESOURCE_TEXT1: u32 = 0x0C40_0008;
const ASSIGNMENT_TEXT1: u32 = 0x0F40_0058;

fn definition(id: u32, name: &str, alias: &str) -> String {
    format!(
        "<ExtendedAttribute><FieldID>{id}</FieldID><FieldName>{name}</FieldName>\
         <Alias>{alias}</Alias></ExtendedAttribute>"
    )
}

fn value(id: u32, value: &str) -> String {
    format!("<ExtendedAttribute><FieldID>{id}</FieldID><Value>{value}</Value></ExtendedAttribute>")
}

fn document() -> String {
    let definitions = [
        definition(TASK_NUMBER1, "Number1", "Priority Band"),
        definition(TASK_FLAG1, "Flag1", "Reviewed"),
        definition(RESOURCE_TEXT1, "Text1", "Department"),
    ]
    .concat();
    let task_values = [
        value(TASK_TEXT1, "hello"),
        value(TASK_NUMBER1, "5"),
        value(TASK_COST1, "12500"),
        format!(
            "<ExtendedAttribute><FieldID>{TASK_DURATION1}</FieldID><Value>PT16H0M0S</Value>\
             <DurationFormat>7</DurationFormat></ExtendedAttribute>"
        ),
        value(TASK_DATE1, "2027-01-04T08:00:00"),
        value(TASK_FLAG1, "1"),
        value(TASK_ENTERPRISE, "North"),
    ]
    .concat();
    format!(
        r#"<Project xmlns="http://schemas.microsoft.com/project">
        <ExtendedAttributes>{definitions}</ExtendedAttributes>
        <Tasks><Task><UID>1</UID>{task_values}</Task>
        <Task><UID>2</UID>{bad}</Task></Tasks>
        <Resources><Resource><UID>1</UID><Name>A</Name>{resource}</Resource></Resources>
        <Assignments><Assignment><UID>1</UID><TaskUID>1</TaskUID><ResourceUID>1</ResourceUID>{assignment}</Assignment></Assignments>
        </Project>"#,
        bad = value(TASK_NUMBER1, "many"),
        resource = value(RESOURCE_TEXT1, "Ops"),
        assignment = value(ASSIGNMENT_TEXT1, "on site"),
    )
}

fn decode(options: ReadOptions) -> Decoded {
    read_with_options(document().as_bytes(), &options).unwrap()
}

fn slot(kind: CustomKind, index: u16) -> FieldKey {
    FieldKey::Shared(CustomSlot { kind, index })
}

fn native(id: u32) -> FieldKey {
    FieldKey::Native {
        format: FormatId::Mspdi,
        id,
    }
}

#[test]
fn values_land_in_shared_slots_typed_by_kind() {
    let decoded = decode(ReadOptions::default());
    let task = &decoded.project.task(TaskId(1)).unwrap().extended;
    assert_eq!(
        task.slot(CustomSlot {
            kind: CustomKind::Text,
            index: 1
        }),
        Some(&Value::Text("hello".into()))
    );
    assert_eq!(
        task.get(&slot(CustomKind::Number, 1)),
        Some(&Value::Number(5.0))
    );
    assert!(
        matches!(task.get(&slot(CustomKind::Cost, 1)), Some(Value::Cost(cost)) if cost.as_major_units() == 125.0)
    );
    assert!(matches!(
        task.get(&slot(CustomKind::Duration, 1)),
        Some(Value::Duration(duration)) if duration.raw == 9_600 && duration.unit.base == BaseUnit::Days
    ));
    assert!(matches!(
        task.get(&slot(CustomKind::Date, 1)),
        Some(Value::Date(date)) if date.to_string() == "2027-01-04T08:00:00"
    ));
    assert_eq!(
        task.get(&slot(CustomKind::Flag, 1)),
        Some(&Value::Flag(true))
    );
    let resource = &decoded.project.resource(ResourceId(1)).unwrap().extended;
    assert_eq!(
        resource.get(&slot(CustomKind::Text, 1)),
        Some(&Value::Text("Ops".into()))
    );
    let assignment = &decoded
        .project
        .assignment(AssignmentId(1))
        .unwrap()
        .extended;
    assert_eq!(
        assignment.get(&slot(CustomKind::Text, 1)),
        Some(&Value::Text("on site".into()))
    );
}

#[test]
fn an_unresolved_field_id_keeps_a_native_key_with_text() {
    let decoded = decode(ReadOptions::default());
    let task = &decoded.project.task(TaskId(1)).unwrap().extended;
    assert_eq!(
        task.get(&native(TASK_ENTERPRISE)),
        Some(&Value::Text("North".into()))
    );
    assert_eq!(native(TASK_ENTERPRISE).to_string(), "mspdi:0x0B408001");
    let unknown: Vec<_> = decoded
        .diagnostics
        .iter()
        .filter(|item| item.code == DiagnosticCode::UnknownValue)
        .collect();
    assert_eq!(unknown.len(), 1, "only the mistyped value is diagnosed");
    let mistyped = &decoded.project.task(TaskId(2)).unwrap().extended;
    assert_eq!(
        mistyped.get(&native(TASK_NUMBER1)),
        Some(&Value::Text("many".into()))
    );
    assert_eq!(mistyped.get(&slot(CustomKind::Number, 1)), None);
}

#[test]
fn the_catalog_keeps_task_definitions_with_aliases() {
    let decoded = decode(ReadOptions::default());
    let catalog: Vec<_> = decoded
        .project
        .custom_fields
        .definitions
        .iter()
        .map(|item| (item.key.to_string(), item.name.clone()))
        .collect();
    assert_eq!(
        catalog,
        [
            ("number1".to_owned(), Some("Priority Band".to_owned())),
            ("flag1".to_owned(), Some("Reviewed".to_owned())),
        ]
    );
}

#[test]
fn read_options_drop_native_keys_and_flags_as_for_mpp() {
    let decoded = decode(ReadOptions {
        preserve_unknown_fields: false,
        include_custom_flags: false,
    });
    let task = &decoded.project.task(TaskId(1)).unwrap().extended;
    assert_eq!(task.get(&native(TASK_ENTERPRISE)), None);
    assert_eq!(task.get(&slot(CustomKind::Flag, 1)), None);
    assert_eq!(
        task.get(&slot(CustomKind::Number, 1)),
        Some(&Value::Number(5.0))
    );
    assert!(task
        .iter()
        .all(|(key, _)| matches!(key, FieldKey::Shared(_))));
    let catalog: Vec<String> = decoded
        .project
        .custom_fields
        .definitions
        .iter()
        .map(|item| item.key.to_string())
        .collect();
    assert_eq!(catalog, ["number1"]);
}

/// Microsoft's `PjField` constants for fields the MPP registry does not list.
const TASK_FLAG11: u32 = 188_743_972;
const TASK_OUTLINE_CODE2: u32 = 188_744_098;
const RESOURCE_FLAG10: u32 = 205_521_022;
const RESOURCE_OUTLINE_CODE1: u32 = 205_521_174;

#[test]
fn flags_and_outline_codes_resolve_by_field_id_without_an_english_definition() {
    let text = format!(
        r#"<Project xmlns="http://schemas.microsoft.com/project">
        <ExtendedAttributes>{}</ExtendedAttributes>
        <Tasks><Task><UID>1</UID>{}</Task></Tasks>
        <Resources><Resource><UID>1</UID><Name>A</Name>{}</Resource></Resources>
        </Project>"#,
        definition(TASK_FLAG1, "Attribut1", "Geprüft"),
        [
            value(TASK_FLAG1, "1"),
            value(TASK_FLAG11, "0"),
            value(TASK_OUTLINE_CODE2, "A.1"),
        ]
        .concat(),
        [
            value(RESOURCE_FLAG10, "1"),
            value(RESOURCE_OUTLINE_CODE1, "Ops")
        ]
        .concat(),
    );
    let decoded = read_with_options(text.as_bytes(), &ReadOptions::default()).unwrap();
    let task = &decoded.project.task(TaskId(1)).unwrap().extended;
    assert_eq!(
        task.get(&slot(CustomKind::Flag, 1)),
        Some(&Value::Flag(true))
    );
    assert_eq!(
        task.get(&slot(CustomKind::Flag, 11)),
        Some(&Value::Flag(false))
    );
    assert_eq!(
        task.get(&slot(CustomKind::OutlineCode, 2)),
        Some(&Value::Text("A.1".into()))
    );
    let resource = &decoded.project.resource(ResourceId(1)).unwrap().extended;
    assert_eq!(
        resource.get(&slot(CustomKind::Flag, 10)),
        Some(&Value::Flag(true))
    );
    assert_eq!(
        resource.get(&slot(CustomKind::OutlineCode, 1)),
        Some(&Value::Text("Ops".into()))
    );
    assert!(decoded.diagnostics.is_empty());

    let options = ReadOptions {
        include_custom_flags: false,
        ..ReadOptions::default()
    };
    let concise = read_with_options(text.as_bytes(), &options).unwrap();
    let task = &concise.project.task(TaskId(1)).unwrap().extended;
    assert!(task
        .iter()
        .all(|(key, _)| *key == slot(CustomKind::OutlineCode, 2)));
}
