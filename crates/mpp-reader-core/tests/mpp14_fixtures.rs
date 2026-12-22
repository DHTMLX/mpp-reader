use mpp_reader::{
    detect, read, read_with_options, CustomKind, CustomSlot, DiagnosticCode, FieldKey, FormatId,
    ReadOptions, Scheduling, TaskId, Value,
};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::{Path, PathBuf};

struct Expected {
    file: &'static str,
    count: usize,
    first: &'static str,
    last: &'static str,
    children: usize,
    children_of_two: usize,
    first_start: &'static str,
    first_finish: &'static str,
}

const EXPECTED: &[Expected] = &[
    Expected {
        file: "01_manual_basic.mpp",
        count: 20,
        first: "01_manual_basic",
        last: "5.3. System Launch — milestone",
        children: 14,
        children_of_two: 1,
        first_start: "2026-09-01T09:00:00",
        first_finish: "2026-09-11T09:00:00",
    },
    Expected {
        file: "02_auto_basic.mpp",
        count: 20,
        first: "02_auto_basic",
        last: "5.3. System Launch — milestone",
        children: 14,
        children_of_two: 1,
        first_start: "2026-09-01T08:00:00",
        first_finish: "2026-10-12T17:00:00",
    },
    Expected {
        file: "03_mixed_scheduling.mpp",
        count: 23,
        first: "03_mixed_scheduling",
        last: "5.4. System Launch — milestone",
        children: 17,
        children_of_two: 1,
        first_start: "2026-09-01T08:00:00",
        first_finish: "2026-10-23T17:00:00",
    },
    Expected {
        file: "04_resources.mpp",
        count: 20,
        first: "04_resources",
        last: "5.3. System Launch — milestone",
        children: 14,
        children_of_two: 1,
        first_start: "2026-09-01T08:00:00",
        first_finish: "2026-10-15T17:00:00",
    },
    Expected {
        file: "05_progress_and_baseline.mpp",
        count: 20,
        first: "05_progress_and_baseline",
        last: "5.3. System Launch — milestone",
        children: 14,
        children_of_two: 1,
        first_start: "2026-09-01T08:00:00",
        first_finish: "2026-10-29T15:24:00",
    },
    Expected {
        file: "06_calendars.mpp",
        count: 23,
        first: "06_calendars",
        last: "5.5. System Launch — milestone",
        children: 17,
        children_of_two: 1,
        first_start: "2026-09-01T08:00:00",
        first_finish: "2026-10-18T12:00:00",
    },
    Expected {
        file: "07_resources_and_custom_fields.mpp",
        count: 21,
        first: "Information System Implementation",
        last: "5.3. System Launch — milestone",
        children: 15,
        children_of_two: 1,
        first_start: "2026-09-01T08:00:00",
        first_finish: "2026-10-15T17:00:00",
    },
    Expected {
        file: "08_advanced_compatibility.mpp",
        count: 32,
        first: "08_advanced_compatibility",
        last: "Recovery Verification",
        children: 27,
        children_of_two: 0,
        first_start: "2026-11-02T08:00:00",
        first_finish: "2026-12-18T17:00:00",
    },
    Expected {
        file: "08_external_dependency_source.mpp",
        count: 4,
        first: "08_external_dependency_source",
        last: "External Project Dependency",
        children: 0,
        children_of_two: 0,
        first_start: "2026-11-02T08:00:00",
        first_finish: "2026-11-06T17:00:00",
    },
    Expected {
        file: "09_calendar_matrix.mpp",
        count: 23,
        first: "Project1",
        last: "R7 layered",
        children: 0,
        children_of_two: 0,
        first_start: "2027-01-04T09:00:00",
        first_finish: "2027-03-17T21:00:00",
    },
    Expected {
        file: "10_assignments.mpp",
        count: 16,
        first: "10_assignments",
        last: "T14 Mixed units effort driven",
        children: 3,
        children_of_two: 0,
        first_start: "2027-01-04T08:00:00",
        first_finish: "2027-01-21T17:00:00",
    },
    Expected {
        file: "13_costs.mpp",
        count: 23,
        first: "13_costs",
        last: "F3 Prorated",
        children: 19,
        children_of_two: 0,
        first_start: "2027-01-04T08:00:00",
        first_finish: "2027-01-08T17:00:00",
    },
];

#[test]
fn fixture_task_snapshots_match() {
    for expected in EXPECTED {
        let bytes = std::fs::read(fixtures().join(expected.file)).unwrap();
        assert_eq!(detect(&bytes), Some(FormatId::Mpp14), "{}", expected.file);
        let decoded = read(&bytes).unwrap();
        let tasks = &decoded.project.tasks;
        assert_eq!(tasks.len(), expected.count, "{}", expected.file);
        assert_eq!(
            tasks.first().and_then(|task| task.name.as_deref()),
            Some(expected.first),
            "{}",
            expected.file
        );
        assert_eq!(
            tasks.last().and_then(|task| task.name.as_deref()),
            Some(expected.last),
            "{}",
            expected.file
        );
        assert_eq!(
            tasks.iter().filter(|task| task.parent.is_some()).count(),
            expected.children,
            "{}",
            expected.file
        );
        assert_eq!(
            tasks[0].start.map(|date| date.to_string()).as_deref(),
            Some(expected.first_start),
            "{}",
            expected.file
        );
        assert_eq!(
            tasks[0].finish.map(|date| date.to_string()).as_deref(),
            Some(expected.first_finish),
            "{}",
            expected.file
        );
        let summary_ids: std::collections::HashSet<TaskId> =
            tasks.iter().filter_map(|task| task.parent).collect();
        for task in tasks {
            let summary = summary_ids.contains(&task.id);
            assert_eq!(task.summary, summary.then_some(true));
            assert!(summary || task.open.is_none(), "leaf task is marked open");
            assert_eq!(decoded.project.task(task.id), Some(task));
            if let Some(parent) = task.parent {
                assert!(
                    decoded.project.task(parent).is_some(),
                    "dangling parent in {}",
                    expected.file
                );
            }
        }
        assert_eq!(
            decoded.project.children(TaskId(2)).count(),
            expected.children_of_two,
            "{}",
            expected.file
        );
    }
}

#[test]
fn project_16_tasks_read_their_secondary_records() {
    // Both files store 93-byte secondary-metadata rows; read as 92, every task
    // lost its active flag, manual mode, stored dates, and GUID.
    for file in ["09_calendar_matrix.mpp", "10_assignments.mpp"] {
        let decoded = read(&std::fs::read(fixtures().join(file)).unwrap()).unwrap();
        let tasks = &decoded.project.tasks;
        let display: Vec<Option<i32>> = tasks.iter().map(|task| task.display_id).collect();
        let order: Vec<Option<i32>> = (0..tasks.len() as i32).map(Some).collect();
        assert_eq!(display, order, "{file}");
        assert!(tasks.iter().all(|task| task.active == Some(true)), "{file}");
        assert!(tasks.iter().all(|task| task.guid.is_some()), "{file}");
        assert!(decoded.diagnostics.iter().all(|diagnostic| {
            diagnostic
                .stream
                .as_deref()
                .is_none_or(|stream| !stream.contains("TBkndTask"))
        }));
    }

    let decoded = read(&std::fs::read(fixtures().join("10_assignments.mpp")).unwrap()).unwrap();
    let manual = decoded.project.task(TaskId(13)).unwrap();
    assert_eq!(manual.name.as_deref(), Some("T12 Manual"));
    assert_eq!(manual.scheduling, Some(Scheduling::Manual));
    assert_eq!(manual.start.unwrap().to_string(), "2027-01-18T08:00:00");
    assert_eq!(manual.finish.unwrap().to_string(), "2027-01-21T17:00:00");
    assert!(decoded
        .project
        .tasks
        .iter()
        .filter(|task| task.id != manual.id)
        .all(|task| task.scheduling == Some(Scheduling::Auto)));
}

#[test]
fn runtime_descriptor_widths_bound_unknown_fixed_fields() {
    let bytes = std::fs::read(fixtures().join("07_resources_and_custom_fields.mpp")).unwrap();
    let decoded = read(&bytes).unwrap();
    for (id, expected_width) in [
        (0x0B40_00C9, 4),
        (0x0B40_00AB, 8),
        (0x0B40_0479, 8),
        (0x0B40_047F, 16),
        (0x0B40_04E7, 4),
    ] {
        let key = FieldKey::Native {
            format: FormatId::Mpp14,
            id,
        };
        for task in &decoded.project.tasks {
            let Some(Value::Binary(raw)) = task.extended.get(&key) else {
                panic!("missing binary field 0x{id:08X} on task {}", task.id.0);
            };
            assert_eq!(raw.len(), expected_width, "field 0x{id:08X}");
        }
    }

    for (entity, categories, total) in [("task", 2, 168), ("resource", 2, 102)] {
        let opaque: Vec<_> = decoded
            .diagnostics
            .iter()
            .filter(|diagnostic| {
                diagnostic.code == DiagnosticCode::OpaqueContent
                    && diagnostic.stream.as_deref() == Some("   114/Props")
                    && diagnostic
                        .message
                        .starts_with(&format!("{entity} field-map metadata category"))
            })
            .collect();
        assert_eq!(opaque.len(), categories, "{entity}");
        assert_eq!(
            opaque.iter().map(|item| item.occurrences).sum::<u32>(),
            total,
            "{entity}"
        );
    }
}

#[test]
fn known_fields_only_omits_every_native_key_and_related_diagnostics() {
    let bytes = std::fs::read(fixtures().join("07_resources_and_custom_fields.mpp")).unwrap();
    let decoded = read_with_options(
        &bytes,
        &ReadOptions {
            preserve_unknown_fields: false,
            include_custom_flags: true,
        },
    )
    .unwrap();

    assert!(decoded.project.properties.extended.is_empty());

    let named_flag = FieldKey::Shared(CustomSlot {
        kind: CustomKind::Flag,
        index: 1,
    });
    assert!(decoded.project.tasks.iter().all(|task| task
        .extended
        .iter()
        .all(|(key, _)| !matches!(key, FieldKey::Native { .. }))));
    assert!(decoded
        .project
        .tasks
        .iter()
        .any(|task| task.extended.get(&named_flag).is_some()));
    assert_eq!(decoded.project.assignments.len(), 17);
    assert!(decoded
        .project
        .assignments
        .iter()
        .all(|assignment| assignment
            .extended
            .iter()
            .all(|(key, _)| !matches!(key, FieldKey::Native { .. }))));
    assert!(decoded
        .diagnostics
        .iter()
        .all(|diagnostic| diagnostic.code != DiagnosticCode::UnknownField));
    assert!(decoded.diagnostics.iter().all(|diagnostic| {
        diagnostic.stream.as_deref() != Some("   114/Props")
            || !diagnostic.message.contains("field-map metadata category")
    }));
}

#[test]
fn custom_flags_can_be_omitted_independently() {
    let bytes = std::fs::read(fixtures().join("07_resources_and_custom_fields.mpp")).unwrap();
    let decoded = read_with_options(
        &bytes,
        &ReadOptions {
            preserve_unknown_fields: true,
            include_custom_flags: false,
        },
    )
    .unwrap();

    assert!(decoded
        .project
        .tasks
        .iter()
        .all(|task| task.extended.iter().all(|(key, _)| !matches!(
            key,
            FieldKey::Shared(CustomSlot {
                kind: CustomKind::Flag,
                ..
            })
        ))));
    assert!(decoded
        .project
        .custom_fields
        .definitions
        .iter()
        .all(|definition| !matches!(
            &definition.key,
            FieldKey::Shared(CustomSlot {
                kind: CustomKind::Flag,
                ..
            })
        )));
    assert!(decoded
        .project
        .tasks
        .iter()
        .any(|task| task.milestone == Some(true)));
    assert!(decoded
        .project
        .tasks
        .iter()
        .any(|task| task.active.is_some()));
    assert!(decoded.project.tasks.iter().any(|task| task
        .extended
        .iter()
        .any(|(key, _)| matches!(key, FieldKey::Native { .. }))));
}

#[test]
fn valid_duration_unit_codes_do_not_emit_unknown_value_diagnostics() {
    let bytes = std::fs::read(fixtures().join("01_manual_basic.mpp")).unwrap();
    let decoded = read(&bytes).unwrap();
    for id in [0x0B40_00B5, 0x0B40_0509] {
        let field = FieldKey::Native {
            format: FormatId::Mpp14,
            id,
        };
        assert!(decoded.diagnostics.iter().all(|diagnostic| {
            diagnostic.code != DiagnosticCode::UnknownValue
                || diagnostic.field.as_ref() != Some(&field)
        }));
    }
}

#[test]
#[cfg(feature = "document-metadata")]
fn standard_document_metadata_is_populated() {
    let bytes = std::fs::read(fixtures().join("01_manual_basic.mpp")).unwrap();
    let decoded = read(&bytes).unwrap();
    assert_eq!(
        decoded.project.properties.title.as_deref(),
        Some("01_manual_basic")
    );
    assert_eq!(
        decoded.project.properties.author.as_deref(),
        Some("Windows User")
    );
    assert_eq!(decoded.project.properties.company.as_deref(), Some("tada!"));
    assert_eq!(decoded.project.properties.subject, None);
    assert_eq!(decoded.project.properties.manager, None);
}

#[test]
fn truncation_and_mutation_never_panic() {
    for expected in EXPECTED {
        let bytes = std::fs::read(fixtures().join(expected.file)).unwrap();
        let mut lengths = vec![
            0,
            1,
            7,
            8,
            31,
            511,
            512,
            4095,
            bytes.len() / 2,
            bytes.len().saturating_sub(1),
        ];
        lengths.sort_unstable();
        lengths.dedup();
        for length in lengths.into_iter().filter(|length| *length < bytes.len()) {
            let outcome = catch_unwind(AssertUnwindSafe(|| read(&bytes[..length])));
            assert!(
                outcome.is_ok(),
                "truncation {length} panicked for {}",
                expected.file
            );
            assert_reported(
                outcome.unwrap(),
                &format!("truncation {length} for {}", expected.file),
            );
        }
        for index in (0..bytes.len()).step_by((bytes.len() / 16).max(1)) {
            let mut changed = bytes.clone();
            changed[index] ^= 0xff;
            let outcome = catch_unwind(AssertUnwindSafe(|| read(&changed)));
            assert!(
                outcome.is_ok(),
                "mutation {index} panicked for {}",
                expected.file
            );
            assert_reported(
                outcome.unwrap(),
                &format!("mutation {index} for {}", expected.file),
            );
        }
    }
}

fn assert_reported(result: Result<mpp_reader::Decoded, mpp_reader::ReadError>, case: &str) {
    if let Ok(decoded) = result {
        assert!(
            !decoded.diagnostics.is_empty(),
            "{case} succeeded without a diagnostic"
        );
    }
}

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/mpp14")
}
