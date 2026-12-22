//! Fixture coverage for the scheduling inputs: work scale, project
//! scheduling properties, and task effort-driven and leveling delay.

use mpp_reader::{read, BaseUnit, Decoded, ScheduleFrom, Task, TaskId, TaskType};
use std::path::Path;

const FIXTURES: &[&str] = &[
    "01_manual_basic.mpp",
    "02_auto_basic.mpp",
    "03_mixed_scheduling.mpp",
    "04_resources.mpp",
    "05_progress_and_baseline.mpp",
    "06_calendars.mpp",
    "07_resources_and_custom_fields.mpp",
    "08_advanced_compatibility.mpp",
    "08_external_dependency_source.mpp",
    "09_calendar_matrix.mpp",
    "10_assignments.mpp",
    "13_costs.mpp",
];

#[test]
fn work_is_decoded_in_hours_as_project_shows_it() {
    // Project's XML for fixture 10: T01 `PT40H`, Alice `PT240H`.
    let decoded = decode("10_assignments.mpp");
    let t01 = task(&decoded, 2);
    assert_eq!(t01.name.as_deref(), Some("T01 Solo full time"));
    assert_eq!(t01.work.unwrap().raw, 2_400_000.0);
    assert_eq!(t01.work.unwrap().as_hours(), 40.0);
    let alice = decoded
        .project
        .resources
        .iter()
        .find(|item| item.name.as_deref() == Some("Alice"))
        .unwrap();
    assert_eq!(alice.work.unwrap().raw, 14_400_000.0);
    assert_eq!(alice.work.unwrap().as_hours(), 240.0);

    // A 3-day task with one full-time resource in a 2010 file.
    let decoded = decode("04_resources.mpp");
    let design = task(&decoded, 8);
    assert_eq!(
        design.name.as_deref(),
        Some("3.1. Architecture Design — 3d")
    );
    assert_eq!(design.work.unwrap().as_hours(), 24.0);
}

#[test]
fn project_scheduling_properties_are_decoded() {
    for &file in FIXTURES {
        let decoded = decode(file);
        let properties = &decoded.project.properties;
        let schedule_from = if file == "08_advanced_compatibility.mpp" {
            ScheduleFrom::Finish
        } else {
            ScheduleFrom::Start
        };
        assert_eq!(properties.schedule_from, Some(schedule_from), "{file}");
        // Fixture 10 switched "honor constraint dates" off (checklist P3).
        assert_eq!(
            properties.honor_constraints,
            Some(file != "10_assignments.mpp"),
            "{file}"
        );
        let task_type = if file == "10_assignments.mpp" {
            TaskType::FixedDuration
        } else {
            TaskType::FixedUnits
        };
        assert_eq!(properties.default_task_type, Some(task_type), "{file}");
        // The three properties, and the assignment field maps (consumed).
        for key in [
            "mpp14:0x02400004",
            "mpp14:0x0240003A",
            "mpp14:0x02400031",
            "mpp14:0x00020017",
            "mpp14:0x03000017",
        ] {
            assert!(
                properties
                    .extended
                    .iter()
                    .all(|(field, _)| field.to_string() != key),
                "{key} left in extended in {file}"
            );
        }
    }
}

#[test]
fn project_2013_tasks_carry_effort_driven_and_leveling_delay() {
    let decoded = decode("10_assignments.mpp");
    for task in &decoded.project.tasks {
        // T04 and T14 (checklist "Effort driven" yes).
        let expected = matches!(task.id.0, 5 | 15);
        assert_eq!(task.effort_driven, Some(expected), "task {}", task.id.0);
        for key in ["mpp14:0x0B400014", "mpp14:0x0B4000B2"] {
            assert!(
                task.extended
                    .iter()
                    .all(|(field, _)| field.to_string() != key),
                "{key} left in extended on task {}",
                task.id.0
            );
        }
    }

    // T07: Project kept 9600 tenths of a minute but in elapsed days.
    let delayed = task(&decoded, 8);
    assert_eq!(delayed.name.as_deref(), Some("T07 Task leveling delay"));
    let delay = delayed.leveling_delay.unwrap();
    assert_eq!(delay.raw, 9_600);
    assert_eq!(delay.unit.base, BaseUnit::Days);
    assert!(delay.unit.elapsed);
    assert!(decoded
        .project
        .tasks
        .iter()
        .filter(|task| task.id != delayed.id)
        .all(|task| task.leveling_delay.map(|value| value.raw) == Some(0)));
}

#[test]
fn project_2010_fixed_work_tasks_are_effort_driven() {
    // Project makes every fixed-work task effort driven; the 2010 bit has no
    // other oracle in the corpus.
    for file in [
        "04_resources.mpp",
        "05_progress_and_baseline.mpp",
        "07_resources_and_custom_fields.mpp",
        "08_advanced_compatibility.mpp",
    ] {
        let tasks = &decode(file).project.tasks;
        let fixed_work: Vec<_> = tasks
            .iter()
            .filter(|task| task.task_type == Some(TaskType::FixedWork))
            .collect();
        assert_eq!(fixed_work.len(), 1, "{file}");
        assert!(
            fixed_work
                .iter()
                .all(|task| task.effort_driven == Some(true)),
            "{file}"
        );
        assert!(
            tasks.iter().any(|task| task.effort_driven == Some(false)),
            "{file}"
        );
    }
}

fn task(decoded: &Decoded, id: i32) -> &Task {
    decoded
        .project
        .task(TaskId(id))
        .unwrap_or_else(|| panic!("task {id}"))
}

fn decode(file: &str) -> Decoded {
    let path = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../fixtures/mpp14")
        .join(file);
    read(&std::fs::read(&path).unwrap_or_else(|_| panic!("read {}", path.display())))
        .unwrap_or_else(|error| panic!("decode {file}: {error}"))
}
