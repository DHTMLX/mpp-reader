//! Fixture coverage for assignments: fixture 10 against Project's own XML
//! (`fixtures/mpp14/10_assignments.xml`) and the values entered in Project, and
//! corpus-wide consistency.

use mpp_reader::{
    read, AssignmentId, BaseUnit, Decoded, FieldKey, FormatId, ResourceId, ResourceKind,
    ScheduleFrom, TaskId, TaskType, Value,
};
use std::collections::HashMap;
use std::path::Path;

/// One row of Project's XML: unique ID, task, resource, units as a fraction
/// (`Units`), work in hours, start, finish, cost in currency units.
struct Row {
    id: i32,
    task: i32,
    resource: i32,
    units: f64,
    work: f64,
    start: &'static str,
    finish: &'static str,
    cost: f64,
}

#[allow(clippy::too_many_arguments)]
const fn row(
    id: i32,
    task: i32,
    resource: i32,
    units: f64,
    work: f64,
    start: &'static str,
    finish: &'static str,
    cost: f64,
) -> Row {
    Row {
        id,
        task,
        resource,
        units,
        work,
        start,
        finish,
        cost,
    }
}

const MON: &str = "2027-01-04T08:00:00";
const FRI: &str = "2027-01-08T17:00:00";

const ROWS: &[Row] = &[
    row(1, 1, 6, 0.25, 10.0, MON, FRI, 0.0),
    row(2, 2, 1, 1.0, 40.0, MON, FRI, 2_000.0),
    row(3, 3, 2, 0.5, 20.0, MON, FRI, 800.0),
    row(4, 4, 1, 1.0, 40.0, MON, FRI, 2_000.0),
    row(5, 4, 3, 2.0, 80.0, MON, FRI, 4_800.0),
    row(6, 5, 1, 1.0, 40.0, MON, FRI, 2_000.0),
    row(7, 5, 3, 1.0, 40.0, MON, FRI, 2_400.0),
    row(8, 6, 3, 0.5, 40.0, MON, "2027-01-15T17:00:00", 2_400.0),
    row(9, 7, 1, 1.0, 40.0, MON, FRI, 2_000.0),
    row(
        10,
        7,
        2,
        1.0,
        40.0,
        "2027-01-06T08:00:00",
        "2027-01-12T17:00:00",
        1_600.0,
    ),
    row(
        11,
        8,
        1,
        1.0,
        24.0,
        "2027-01-05T08:00:00",
        "2027-01-07T17:00:00",
        1_200.0,
    ),
    row(12, 9, 1, 1.0, 24.0, MON, "2027-01-06T17:00:00", 1_200.0),
    // Concrete (material): 10 t, finish 09:00 as Project stores it.
    row(13, 9, 7, 10.0, 10.0, MON, "2027-01-04T09:00:00", 0.0),
    row(14, 10, 2, 1.0, 16.0, MON, "2027-01-05T17:00:00", 640.0),
    // Travel (cost): the XML has no units; the file stores 100%.
    row(15, 10, 8, 1.0, 16.0, MON, "2027-01-05T17:00:00", 500.0),
    row(16, 12, 4, 1.0, 40.0, MON, "2027-01-11T17:00:00", 0.0),
    row(
        17,
        13,
        1,
        1.0,
        32.0,
        "2027-01-18T08:00:00",
        "2027-01-21T17:00:00",
        1_600.0,
    ),
    row(18, 15, 2, 0.5, 16.0, MON, "2027-01-07T17:00:00", 640.0),
    row(19, 15, 3, 1.0, 32.0, MON, "2027-01-07T17:00:00", 1_920.0),
];

const WITH_ASSIGNMENTS: &[&str] = &[
    "04_resources.mpp",
    "05_progress_and_baseline.mpp",
    "06_calendars.mpp",
    "07_resources_and_custom_fields.mpp",
    "08_advanced_compatibility.mpp",
    "09_calendar_matrix.mpp",
    "10_assignments.mpp",
];

#[test]
fn fixture_10_assignments_match_projects_xml() {
    let decoded = decode("10_assignments.mpp");
    let project = &decoded.project;
    let ids: Vec<i32> = project.assignments.iter().map(|item| item.id.0).collect();
    assert_eq!(ids, (1..=19).collect::<Vec<_>>());

    for expected in ROWS {
        let id = expected.id;
        let assignment = project.assignment(AssignmentId(id)).unwrap();
        assert_eq!(assignment.task, TaskId(expected.task), "A{id}");
        assert_eq!(assignment.resource, ResourceId(expected.resource), "A{id}");
        close(assignment.units.unwrap().as_fraction(), expected.units, id);
        close(assignment.work.unwrap().as_hours(), expected.work, id);
        assert_eq!(
            assignment.start.unwrap().to_string(),
            expected.start,
            "A{id}"
        );
        assert_eq!(
            assignment.finish.unwrap().to_string(),
            expected.finish,
            "A{id}"
        );
        close(assignment.cost.unwrap().as_major_units(), expected.cost, id);
        // Only A2 has progress; the XML's remaining cost is the rest.
        let actual_cost = if id == 2 { 1_000.0 } else { 0.0 };
        close(
            assignment.actual_cost.unwrap().as_major_units(),
            actual_cost,
            id,
        );
        close(
            assignment.remaining_cost.unwrap().as_major_units(),
            expected.cost - actual_cost,
            id,
        );
        // The XML's `OvertimeWork` is zero everywhere; the field is not stored.
        assert_eq!(assignment.overtime_work, None, "A{id}");
        // Every row but A10 has no assignment delay; none is leveled. A15's
        // XML says `LevelingDelay 1`; the file stores 0.
        let delay = if id == 10 { 9_600 } else { 0 };
        assert_eq!(assignment.delay.unwrap().raw, delay, "A{id}");
        let leveling_delay = assignment.leveling_delay.unwrap();
        assert_eq!(leveling_delay.raw, 0, "A{id}");
        // `LevelingDelayFormat` 7: days.
        assert_eq!(leveling_delay.unit.base, BaseUnit::Days, "A{id}");
        assert!(!leveling_delay.unit.elapsed, "A{id}");
        assert!(assignment.guid.is_some(), "A{id}");
    }

    // A2: T01 at 50% complete.
    let a2 = project.assignment(AssignmentId(2)).unwrap();
    close(a2.actual_work.unwrap().as_hours(), 20.0, 2);
    close(a2.remaining_work.unwrap().as_hours(), 20.0, 2);
    // A1: the progress rolled up to the summary assignment (1 h 40 min).
    let a1 = project.assignment(AssignmentId(1)).unwrap();
    close(a1.actual_work.unwrap().as_minutes(), 100.0, 1);
    close(a1.remaining_work.unwrap().as_minutes(), 500.0, 1);
    // A13 is a material quantity: 10 t, not 1000%.
    let a13 = project.assignment(AssignmentId(13)).unwrap();
    assert_eq!(a13.units.unwrap().raw, 100_000.0);

    // S2/S3: the null-resource rows 20 (T10) and 21 (T13) are not decoded.
    assert!(project.assignment(AssignmentId(20)).is_none());
    assert!(project.assignment(AssignmentId(21)).is_none());
    // R5: Eve has no assignment.
    let eve = project
        .resources
        .iter()
        .find(|item| item.name.as_deref() == Some("Eve"))
        .unwrap();
    assert!(project
        .assignments
        .iter()
        .all(|item| item.resource != eve.id));

    // P1–P3.
    let properties = &project.properties;
    assert_eq!(properties.schedule_from, Some(ScheduleFrom::Start));
    assert_eq!(properties.default_task_type, Some(TaskType::FixedDuration));
    assert_eq!(properties.honor_constraints, Some(false));
}

#[test]
fn fixture_08_overtime_work_is_decoded() {
    // A snapshot: fixture 08 has no XML. Only assignment 41 has overtime.
    let decoded = decode("08_advanced_compatibility.mpp");
    for assignment in &decoded.project.assignments {
        let hours = assignment.overtime_work.map(|work| work.as_hours());
        let expected = (assignment.id == AssignmentId(41)).then_some(8.0);
        assert_eq!(hours, expected, "A{}", assignment.id.0);
    }
}

#[test]
fn assignments_are_consistent_with_their_tasks_and_resources() {
    let task_guid = FieldKey::Native {
        format: FormatId::Mpp14,
        id: 0x0F40_027D,
    };
    for &file in WITH_ASSIGNMENTS {
        let decoded = decode(file);
        let project = &decoded.project;
        assert!(!project.assignments.is_empty(), "{file}");
        let mut task_work: HashMap<TaskId, f64> = HashMap::new();
        let mut resource_work: HashMap<ResourceId, f64> = HashMap::new();
        for assignment in &project.assignments {
            let id = assignment.id.0;
            let task = project.task(assignment.task).unwrap();
            let resource = project.resource(assignment.resource).unwrap();
            assert_eq!(project.assignment(assignment.id), Some(assignment));

            // The secondary record names the assignment's own task.
            let Some(Value::Guid(guid)) = assignment.extended.get(&task_guid) else {
                panic!("{file} A{id}: no task GUID");
            };
            assert_eq!(Some(*guid), task.guid, "{file} A{id}");
            assert!(assignment.guid.is_some(), "{file} A{id}");

            assert!(
                task.start.unwrap() <= assignment.start.unwrap()
                    && assignment.finish.unwrap() <= task.finish.unwrap(),
                "{file} A{id}: outside its task"
            );
            if resource.kind != Some(ResourceKind::Work) {
                continue;
            }
            let work = assignment.work.unwrap().raw;
            *task_work.entry(task.id).or_default() += work;
            if task.active != Some(false) {
                *resource_work.entry(resource.id).or_default() += work;
            }
        }

        // A leaf task's work is the sum of its work-resource assignments.
        for task in &project.tasks {
            if task.id == TaskId(0) || task.summary == Some(true) {
                continue;
            }
            let sum = task_work.get(&task.id).copied().unwrap_or(0.0);
            close(sum, task.work.unwrap().raw, task.id.0);
        }
        // A work resource's work is the sum over the active tasks.
        for resource in &project.resources {
            if resource.kind != Some(ResourceKind::Work) {
                continue;
            }
            // System Administrator: 8 h assigned, 0 h on the resource.
            if file == "08_advanced_compatibility.mpp" && resource.id == ResourceId(16) {
                continue;
            }
            let sum = resource_work.get(&resource.id).copied().unwrap_or(0.0);
            close(sum, resource.work.unwrap().raw, resource.id.0);
        }
    }
}

fn close(actual: f64, expected: f64, id: i32) {
    assert!(
        (actual - expected).abs() < 1e-6,
        "#{id}: {actual} != {expected}"
    );
}

fn decode(file: &str) -> Decoded {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mpp14")
        .join(file);
    read(&std::fs::read(&path).unwrap_or_else(|_| panic!("read {}", path.display())))
        .unwrap_or_else(|error| panic!("decode {file}: {error}"))
}
